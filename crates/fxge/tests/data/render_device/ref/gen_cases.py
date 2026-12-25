#!/usr/bin/env python3
"""Writes the cases of the render device reference.

usage: gen_cases.py cases.txt

A case is a render device over a fresh bitmap and the calls made on it:

    case <name>
    dev <format> <width> <height> <rgb byte order> <init> <backdrop> <wrap>
    <call>
    ...
    end

Before the cases the paths they draw are listed, "path <name> <points>"; a
call names its path, "@<name>".

ref/driver.cpp says what the calls are and how paths, matrices, graph
states, colours and bitmaps are written (floats are the eight hex digits of
their bits, so that both sides read the same number). The cases are
deterministic: the generator below is seeded with a constant.

What is covered, of CFX_RenderDevice:

- DrawPath: paths of two points (the cosmetic line and what it falls back
  to), rectangles (FillRect in place of the path: whole and fractional
  coordinates, the rounding of the edges, rectangles without width or
  height, tiny, huge and not numbers, with rect_aa, through matrices that
  scale, mirror, turn by quarters and do not keep a rectangle one), paths
  without area (lines there and back, palindromes, folded lines, several
  sub paths, curves; adjusted to the pixel grid or not, aliased or not),
  fill and stroke in one call with a stroke that is not opaque (drawn into
  a bitmap of its own over a copy of the device) and with one that is,
  strokes alone, fills alone, the text flags, group knockout;
- every format the AGG driver takes, the colour ones in both byte orders,
  with and without a backdrop;
- clips: SetClip_Rect, SetClip_PathFill, SetClip_PathStroke, SetBaseClip,
  SaveState and RestoreState nested, StateRestorer; the clip box that the
  device holds is written after every call;
- FillRect, GetDIBits, CreateCompatibleBitmap;
- SetDIBits, SetDIBitsWithBlend (every blend mode), StretchDIBits,
  StretchDIBitsWithFlagsAndBlend, SetBitMask, StretchBitMask,
  StretchBitMaskWithFlags, StartDIBits, StartDIBitsWithBlend and
  ContinueDIBits;
- DrawFillRect (both), DrawStrokeRect, DrawStrokeLine, DrawBorder (every
  style), DrawFillArea, DrawShadow;
- MultiplyAlpha, MultiplyAlphaMask, Clear, GetFlipMatrix, the getters;
- with a driver that answers differently from the AGG driver (see
  WrappedDriver in ref/driver.cpp): the branches for drivers that cannot
  read their pixels, blend, take images with alpha, that draw cosmetic
  lines themselves, that do not fill rectangles, whose type is 0 and that
  have a base clip;
- in a third of the cases, every call that the device makes on its driver,
  with what it passes.

In some cases the original stops in a CHECK (a device of one bit per pixel,
half a curve at the end of a path without area, a sub path that begins with
a line, a dashed stroke through a matrix without scale, an image turned with
an alpha above 1, a knockout group in a mask with a backdrop, FillRect()
failing in a driver that can read its pixels, ...): the driver marks those,
and the port only has to get through them.

The cases with colours whose components are not numbers and with a
transparency below zero (drawfillrectcolor-rgbnan-*, drawfillrectcolor-*--1-*
and the drawborder cases that take such colours) make CFX_Color::ToFXColor()
convert a float that is not a number, or a negative int, in a way that C++
leaves undefined (the sanitizer build stops there); the expected results
have what the ARM processor does, which is what Rust's `as` does.

Not here: a path with more than two points that begins with a line and is
filled (agg's rasterizer then reads members that the original does not
initialize; see ../../agg_device/ref/gen_cases.py), DrawFillArea without
points and DrawShadow over a rectangle so far from zero that a step of one
does not change the float (the original then never ends).
"""

import math
import random
import struct
import sys

R = random.Random(20261226)

CASES = []

NAN = float("nan")
INF = float("inf")


def f(x):
    """A float as the hex digits of its bits."""
    return "%08x" % struct.unpack("<I", struct.pack("<f", x))[0]


# The paths that the cases use, each written once at the head of the file
# ("path <name> <points>") and named ("@<name>") in the calls.
PATHS = {}


def path(points):
    if not points:
        return "-"
    spec = ";".join("%s:%s:%s" % (t, f(x), f(y)) for t, x, y in points)
    if spec not in PATHS:
        PATHS[spec] = "p%d" % len(PATHS)
    return "@" + PATHS[spec]


def matrix(m):
    if m is None:
        return "-"
    return ",".join(f(v) for v in m)


def gs(cap=0, join=0, miter=10.0, width=1.0, phase=0.0, dashes=()):
    return "%d,%d,%s,%s,%s,%s" % (
        cap,
        join,
        f(miter),
        f(width),
        f(phase),
        ":".join(f(d) for d in dashes) if dashes else "-",
    )


def seed():
    return "%08x" % R.randrange(1, 1 << 32)


def color(alpha):
    return "%02x%06x" % (alpha, R.randrange(1 << 24))


def src(kind, w, h):
    return "%s:%d:%d:%s" % (kind, w, h, seed())


def dev(fmt, rbo=0, init=None, backdrop="-", w=16, h=12, wrap="-"):
    if init is None:
        init = "r" + seed()
    if backdrop == "r":
        backdrop = "r" + seed()
    return "dev %s %d %d %d %s %s %s" % (fmt, w, h, rbo, init, backdrop, wrap)


NAMES = set()


def case(name, dev_line, calls):
    assert name not in NAMES, name
    NAMES.add(name)
    # Every third device that would be made over the AGG driver itself is
    # made over a driver that writes down what it is called with (see
    # WrappedDriver in ref/driver.cpp), so that what the device hands on
    # is compared as well as what comes of it.
    if dev_line.endswith(" -") and len(NAMES) % 3 == 0:
        dev_line = dev_line[:-1] + "256"
    CASES.append("case %s" % name)
    CASES.append(dev_line)
    CASES.extend(calls)
    CASES.append("end")


# The flags of the fill options.
ALIASED = 1
FULL_COVER = 2
ZERO_AREA = 4
STROKE_TEXT = 8
ADJUST_STROKE = 16
RECT_AA = 32
STROKE = 64
TEXT = 128


def draw(p, m=None, g=None, fill="00000000", stroke="00000000", ftype="w", flags=0):
    return "draw %s %s %s %s %s %s %d" % (
        path(p),
        matrix(m),
        g if g else "-",
        fill,
        stroke,
        ftype,
        flags,
    )


def clipfill(p, m=None, ftype="w", flags=0):
    return "clipfill %s %s %s %d" % (path(p), matrix(m), ftype, flags)


def clipstroke(p, m, g):
    return "clipstroke %s %s %s" % (path(p), matrix(m), g)


def cliprect(l, t, r, b):
    return "cliprect %d %d %d %d" % (l, t, r, b)


def fillrect(l, t, r, b, c):
    return "fillrect %d %d %d %d %s" % (l, t, r, b, c)


def frect(l, b, r, t):
    return ",".join(f(v) for v in (l, b, r, t))


def col(kind, *values):
    if kind == "t":
        return "t"
    return ",".join([kind] + [f(v) for v in values])


# The formats of the device, with the byte orders each is drawn in.
DEVS = [
    ("mask8", 0),
    ("rgb8", 0),
    ("bgr", 0),
    ("bgr", 1),
    ("bgrx", 0),
    ("bgrx", 1),
    ("bgra", 0),
    ("bgra", 1),
]
ALPHAS = [0, 1, 128, 254, 255]
SOURCES = ["mask1", "rgb1", "rgb1p", "mask8", "rgb8", "rgb8p", "bgr", "bgrx", "bgra"]
COLOR_SOURCES = ["rgb1", "rgb1p", "rgb8", "rgb8p", "bgr", "bgrx", "bgra"]
MASK_SOURCES = ["mask1", "mask8"]

# Paths, for a device of 16 by 12 pixels.
TRI = [("m", 2, 1.5), ("l", 14, 3), ("L", 6.5, 11)]
QUAD = [("m", 3, 2), ("l", 13, 4), ("l", 12, 10), ("L", 2, 8)]
RECT = [("m", 3.25, 9.5), ("l", 3.25, 2.5), ("l", 12.75, 2.5), ("L", 12.75, 9.5)]
RECT_INT = [("m", 4, 9), ("l", 4, 3), ("l", 11, 3), ("L", 11, 9)]
STAR = [
    (
        "m" if k == 0 else ("L" if k == 4 else "l"),
        8 + 5.5 * math.sin(math.radians(144 * k)),
        6 - 5.5 * math.cos(math.radians(144 * k)),
    )
    for k in range(5)
]
NESTED_SAME = [
    ("m", 1, 1), ("l", 15, 1), ("l", 15, 11), ("L", 1, 11),
    ("m", 5, 4), ("l", 11, 4), ("l", 11, 8), ("L", 5, 8),
]
BLOB = [
    ("m", 2, 6), ("b", 2, 0), ("b", 14, 0), ("b", 14, 6),
    ("b", 14, 12), ("b", 2, 12), ("B", 2, 6),
]
CURVE = [("m", 1, 10), ("b", 4, -4), ("b", 10, 16), ("b", 15, 2)]
TINY = [("m", 5.2, 5.2), ("l", 5.6, 5.3), ("L", 5.4, 5.7)]
HUGE = [("m", -100000, -100000), ("l", 100000, -50000), ("L", 0, 100000)]
ENORMOUS = [("m", -1e10, -1e10), ("l", 1e10, -1e10), ("L", 0, 3e10)]
EDGE = [("m", -32000, 3), ("l", 32000, 5), ("l", 32000, 8), ("L", -32000, 7)]
OFF = [("m", 30, 30), ("l", 40, 30), ("L", 35, 40)]
PARTIAL = [("m", -5, -3), ("l", 10, 5), ("L", -2, 14)]
OPEN2 = [("m", 1, 1), ("l", 7, 2), ("l", 3, 6), ("m", 9, 5), ("l", 15, 6), ("l", 11, 11)]
SINGLE_MOVE = [("m", 4, 4)]
MOVES = [("m", 4, 4), ("m", 6, 6), ("M", 8, 3)]
NANPATH = [("m", NAN, 3), ("l", 10, INF), ("L", -INF, 8)]
NANPATH2 = [("m", 2, 2), ("l", NAN, NAN), ("l", 12, 3), ("L", 7, 10)]
POLYLINE = [("m", 2, 9), ("l", 6, 2), ("l", 8, 9), ("l", 13, 3)]
BEZ_SHORT = [("m", 2, 2), ("b", 5, 9), ("b", 9, 2)]
LINE_FIRST = [("l", 2, 2), ("l", 10, 8), ("l", 3, 10)]

# Paths of two points.
HLINE = [("m", 2, 6), ("l", 14, 6)]
VLINE = [("m", 8.5, 1), ("l", 8.5, 11)]
DIAG = [("m", 1, 1), ("l", 15, 11)]
FRACLINE = [("m", 2.3, 4.7), ("l", 13.6, 4.7)]
SHORTLINE = [("m", 5.2, 5.2), ("l", 5.6, 5.3)]
ZEROLINE = [("m", 5, 5), ("l", 5, 5)]
ZEROLINE_CLOSED = [("m", 5, 5), ("L", 5, 5)]
CLOSEDLINE = [("m", 3, 9), ("L", 12, 2)]
TWOMOVES = [("m", 3, 3), ("m", 12, 8)]
TWOLINES = [("l", 3, 8), ("l", 12, 3)]
MOVEBEZ = [("m", 3, 3), ("b", 12, 8)]
LONG = [("m", -50000, 6), ("l", 50000, 6.5)]
OFFLINE = [("m", 30, 30), ("l", 40, 35)]
NANLINE = [("m", 2, NAN), ("l", 12, 6)]
INFLINE = [("m", 2, 3), ("l", INF, 6)]
TWO_POINT = [
    ("hline", HLINE), ("vline", VLINE), ("diag", DIAG), ("fracline", FRACLINE),
    ("shortline", SHORTLINE), ("zeroline", ZEROLINE), ("zeroclosed", ZEROLINE_CLOSED),
    ("closedline", CLOSEDLINE), ("twomoves", TWOMOVES), ("twolines", TWOLINES),
    ("movebez", MOVEBEZ), ("long", LONG), ("offline", OFFLINE), ("nanline", NANLINE),
    ("infline", INFLINE),
]

# Paths without area.
RETURN = [("m", 3, 6), ("l", 12, 6), ("l", 3, 6)]
RETURN_V = [("m", 8, 2), ("l", 8, 10), ("l", 8, 2)]
RETURN_D = [("m", 2.4, 2.6), ("l", 13.3, 9.7), ("l", 2.4, 2.6)]
RETURN_CLOSED = [("m", 3, 6), ("l", 12, 6), ("L", 3, 6)]
RETURN_NOT = [("m", 3, 6), ("l", 12, 6), ("l", 3, 6.5)]
SAME3 = [("m", 5, 5), ("l", 5, 5), ("l", 5, 5)]
PAL5 = [("m", 2, 3), ("l", 7, 3), ("l", 12, 8), ("l", 7, 3), ("l", 2, 3)]
PAL7 = [("m", 2, 9), ("l", 5, 2), ("l", 9, 9), ("l", 13, 4), ("l", 9, 9), ("l", 5, 2), ("L", 2, 9)]
PAL5_BEZ = [("m", 2, 3), ("b", 7, 3), ("b", 12, 8), ("b", 7, 3), ("l", 2, 3)]
PAL4 = [("m", 2, 3), ("l", 7, 3), ("l", 7, 3), ("l", 2, 3)]
FOLD_V = [("m", 6, 2), ("l", 6, 10), ("l", 6, 5), ("l", 12, 5)]
FOLD_V_PREV = [("m", 6, 6), ("l", 6, 8), ("l", 6, 1), ("l", 2, 1)]
FOLD_H = [("m", 2, 6), ("l", 13, 6), ("l", 5, 6), ("l", 5, 10)]
FOLD_H_PREV = [("m", 9, 4), ("l", 11, 4), ("l", 2, 4), ("L", 2, 9)]
FOLD_D = [("m", 2, 2), ("l", 10, 8), ("l", 6, 5), ("l", 12, 3)]
FOLD_D_NOT = [("m", 2, 2), ("l", 10, 8), ("l", 6, 5.5), ("l", 12, 3)]
FOLD_LAST = [("m", 2, 6), ("l", 9, 2), ("l", 13, 6), ("l", 4, 6)]
COLLINEAR = [("m", 2, 6), ("l", 9, 6), ("L", 14, 6)]
FOLD_BEZ = [("m", 2, 2), ("b", 4, 8), ("b", 8, 8), ("b", 10, 2), ("l", 10, 9), ("l", 10, 4), ("l", 3, 4)]
ZEROLINE2 = [("m", 5, 5), ("l", 5, 5), ("m", 9, 3), ("l", 9, 3), ("m", 2, 8), ("l", 2, 8), ("l", 4, 9)]
MULTI = RETURN + TRI + FOLD_V + SINGLE_MOVE + [("m", 1, 10), ("l", 14, 10.5), ("l", 1, 10)]
MULTI2 = PAL5 + FOLD_H + [("m", 13, 1), ("l", 13, 11)]
RECT_FLAT = [("m", 3, 5), ("l", 3, 5), ("l", 12, 5), ("L", 12, 5)]
ZERO_AREA_PATHS = [
    ("return", RETURN), ("returnv", RETURN_V), ("returnd", RETURN_D),
    ("returnclosed", RETURN_CLOSED), ("returnnot", RETURN_NOT), ("same3", SAME3),
    ("pal5", PAL5), ("pal7", PAL7), ("pal5bez", PAL5_BEZ), ("pal4", PAL4),
    ("foldv", FOLD_V), ("foldvprev", FOLD_V_PREV), ("foldh", FOLD_H),
    ("foldhprev", FOLD_H_PREV), ("foldd", FOLD_D), ("folddnot", FOLD_D_NOT),
    ("foldlast", FOLD_LAST), ("collinear", COLLINEAR), ("foldbez", FOLD_BEZ),
    ("zeroline2", ZEROLINE2), ("multi", MULTI), ("multi2", MULTI2),
    ("rectflat", RECT_FLAT), ("move", SINGLE_MOVE), ("moves", MOVES),
    ("tri", TRI), ("star", STAR), ("nested", NESTED_SAME), ("blob", BLOB),
    ("open2", OPEN2), ("bezshort", BEZ_SHORT), ("linefirst", LINE_FIRST),
    ("nan2", NANPATH2), ("empty", []),
]


def rect_path(l, t, r, b, kind="closed"):
    """A rectangle, as CFX_Path::AppendRect() makes it and otherwise."""
    if kind == "closed":
        return [("m", l, b), ("l", l, t), ("l", r, t), ("L", r, b)]
    if kind == "five":
        return [("m", l, b), ("l", l, t), ("l", r, t), ("l", r, b), ("l", l, b)]
    if kind == "fiveclosed":
        return [("m", l, b), ("l", l, t), ("l", r, t), ("l", r, b), ("L", l, b)]
    if kind == "open":
        return [("m", l, b), ("l", l, t), ("l", r, t), ("l", r, b)]
    if kind == "ccw":
        return [("m", l, b), ("l", r, b), ("l", r, t), ("L", l, t)]
    if kind == "fivenot":
        return [("m", l, b), ("l", l, t), ("l", r, t), ("l", r, b), ("l", l, b + 0.5)]
    if kind == "bez":
        return [("m", l, b), ("l", l, t), ("b", r, t), ("L", r, b)]
    if kind == "skew":
        return [("m", l, b), ("l", l + 1, t), ("l", r, t), ("L", r, b)]
    raise ValueError(kind)


# Rectangles: left, top, right, bottom.
RECTS = [
    ("int", (4, 3, 11, 9)),
    ("frac", (3.25, 2.5, 12.75, 9.5)),
    ("shrinkleft", (3.7, 2.2, 12.4, 9.9)),
    ("shrinkright", (3.2, 2.7, 12.3, 9.1)),
    ("shrinkboth", (3.9, 2.9, 12.8, 9.05)),
    ("half", (3.5, 2.5, 12.5, 9.5)),
    ("tinyw", (5.2, 3, 5.6, 9)),
    ("tinyh", (4, 6.3, 11, 6.4)),
    ("dot", (5.3, 3.3, 5.4, 3.6)),
    ("cross", (5.8, 3.7, 6.3, 4.2)),
    ("zerow", (5, 3, 5, 9)),
    ("zerowfrac", (5.5, 3, 5.5, 9)),
    ("zeroh", (4, 6, 11, 6)),
    ("zerohfrac", (4, 6.5, 11, 6.5)),
    ("inverted", (11, 9, 4, 3)),
    ("neg", (-5, -4, 3, 2)),
    ("negfrac", (-5.5, -4.25, 3.75, 2.5)),
    ("off", (20, 20, 30, 30)),
    ("over", (-10, -10, 40, 40)),
    ("big", (-100000, -100000, 100000, 100000)),
    ("huge", (-1e10, -1e10, 1e10, 1e10)),
    ("hugeleft", (-1e10, 3, 11, 9)),
    ("hugeright", (4, 3, 1e10, 9)),
    ("far", (2.1e9, 3, 2.2e9, 9)),
    ("farleft", (-2.2e9, 3, -2.1e9, 9)),
    ("max", (2147483648.0, 3, 2147483648.0, 9)),
    ("maxh", (4, 2147483648.0, 11, 2147483648.0)),
    ("min", (-2147483648.0, 3, -2147483648.0, 9)),
    ("nan", (NAN, 3, 11, 9)),
    ("nanb", (4, 3, 11, NAN)),
    ("inf", (4, 3, INF, 9)),
    ("neginf", (-INF, -INF, 11, 9)),
]


def rot(deg, cx=8.0, cy=6.0, s=1.0):
    c = math.cos(math.radians(deg)) * s
    n = math.sin(math.radians(deg)) * s
    return (c, n, -n, c, cx - c * cx + n * cy, cy - n * cx - c * cy)


MATRICES = [
    ("none", None),
    ("ident", (1, 0, 0, 1, 0, 0)),
    ("scale2", (2, 0, 0, 2, -8, -6)),
    ("half", (0.5, 0, 0, 0.5, 4, 3)),
    ("frac", (1, 0, 0, 1, 0.37, 0.61)),
    ("flipy", (1, 0, 0, -1, 0, 12)),
    ("flipx", (-1, 0, 0, 1, 16, 0)),
    ("turn90", (0, 1, -1, 0, 14, -1)),
    ("turn180", (-1, 0, 0, -1, 16, 12)),
    ("turn270", (0, -1, 1, 0, 2, 13)),
    ("swap", (0, 1, 1, 0, 2, -2)),
    ("rot90", rot(90)),
    ("rot30", rot(30)),
    ("rot200s", rot(200, s=1.3)),
    ("shear", (1, 0.3, 0.6, 1, -3, -1)),
    ("nonuni", (1.5, 0, 0, 0.6, -2, 2)),
    ("tall", (0.2, 0, 0, 3, 6, -12)),
    ("big", (100, 0, 0, 100, -800, -600)),
    ("small", (0.01, 0, 0, 0.01, 8, 6)),
    ("singular", (1, 2, 0.5, 1, 0, 0)),
    ("zero", (0, 0, 0, 0, 5, 5)),
    ("zeroab", (0, 0, 1, 1, 3, 3)),
    ("nanm", (NAN, 0, 0, 1, 0, 0)),
    ("infm", (INF, 0, 0, 1, 0, 0)),
    ("far", (1, 0, 0, 1, 3e9, 0)),
]
SOME_MATRICES = [m for m in MATRICES if m[0] in ("none", "ident", "scale2", "frac", "flipy", "turn90", "rot30", "shear", "small", "zero", "nanm")]


class Cycle:
    """Goes through the devices, so that every family of cases meets every
    format."""

    def __init__(self, start=0):
        self.k = start

    def dev(self, **kw):
        fmt, rbo = DEVS[self.k % 8]
        self.k += 1
        return ("%s%d" % (fmt, rbo), dev(fmt, rbo, **kw))


def rects():
    c = Cycle()
    k = 0
    # Every rectangle, as AppendRect() makes it, in two formats.
    for rname, (l, t, r, b) in RECTS:
        for n in range(2):
            dname, d = c.dev()
            k += 1
            case(
                "rect-%s-%d-%s" % (rname, n, dname),
                d,
                [draw(rect_path(l, t, r, b), None, None, fill=color(ALPHAS[1 + k % 4]), ftype="we"[k % 2])],
            )
    # The other ways to write one, and what is nearly one.
    for kind in ("five", "fiveclosed", "open", "ccw", "fivenot", "bez", "skew"):
        for rname in ("int", "frac", "shrinkleft", "zerow", "tinyw"):
            l, t, r, b = dict(RECTS)[rname]
            dname, d = c.dev()
            k += 1
            case(
                "rectkind-%s-%s-%s" % (kind, rname, dname),
                d,
                [draw(rect_path(l, t, r, b, kind), None, None, fill=color(ALPHAS[1 + k % 4]), ftype="we"[k % 2])],
            )
    # Matrices.
    for mname, m in MATRICES[1:]:
        for rname in ("int", "frac", "shrinkleft", "shrinkright", "tinyw", "zeroh", "neg", "over"):
            if (k + len(rname)) % 2 and rname != ("int", "frac")[len(mname) % 2]:
                k += 1
                continue
            l, t, r, b = dict(RECTS)[rname]
            dname, d = c.dev()
            k += 1
            case(
                "rectmatrix-%s-%s-%s" % (mname, rname, dname),
                d,
                [draw(rect_path(l, t, r, b, ("closed", "five")[k % 2]), m, None, fill=color(ALPHAS[1 + k % 4]), ftype="w")],
            )
    # The options, the fill type, and a stroke that is or is not seen.
    for flags in (0, RECT_AA, ALIASED, FULL_COVER, TEXT, STROKE, ZERO_AREA, STROKE_TEXT, RECT_AA | ALIASED, RECT_AA | STROKE):
        for ftype in "nwe":
            for g, stroke_alpha in ((None, 255), (gs(0, 0, 10, 2), 0), (gs(0, 0, 10, 2), 128), (gs(1, 1, 10, 1.5), 255)):
                if ftype == "e" and (g or flags not in (0, RECT_AA)):
                    continue
                rname = ("int", "frac", "zerow", "shrinkboth")[k % 4]
                l, t, r, b = dict(RECTS)[rname]
                dname, d = c.dev()
                k += 1
                case(
                    "rectopt-f%d-%s-%d-%s-%s" % (flags, ftype, k, rname, dname),
                    d,
                    [draw(rect_path(l, t, r, b), None, g, fill=color(ALPHAS[k % 5]), stroke=color(stroke_alpha), ftype=ftype, flags=flags)],
                )
    # Under a clip, and with a backdrop.
    for rname in ("int", "frac", "over", "zerow", "neg"):
        l, t, r, b = dict(RECTS)[rname]
        for clip in (cliprect(2, 2, 9, 7), clipfill(BLOB), clipfill(OFF)):
            dname, d = c.dev(backdrop=("-", "r", "self")[k % 3])
            k += 1
            case(
                "rectclip-%s-%d-%s" % (rname, k, dname),
                d,
                [clip, draw(rect_path(l, t, r, b), None, None, fill=color(ALPHAS[1 + k % 4]), ftype="w")],
            )
    # A driver that does not fill rectangles: the path is drawn after all.
    for rname in ("int", "frac", "zerow", "zerowfrac", "zeroh", "tinyw", "off", "huge", "nan"):
        l, t, r, b = dict(RECTS)[rname]
        for mname, m in (("none", None), ("frac", (1, 0, 0, 1, 0.37, 0.61)), ("flipy", (1, 0, 0, -1, 0, 12))):
            fmt, rbo = DEVS[k % 8]
            k += 1
            case(
                "rectnofill-%s-%s-%s%d" % (rname, mname, fmt, rbo),
                dev(fmt, rbo, wrap=str(1 | 32 | (8 if k % 2 else 0))),
                [draw(rect_path(l, t, r, b), m, None, fill=color(ALPHAS[1 + k % 4]), ftype="we"[k % 2], flags=(0, ALIASED)[k % 2])],
            )
    # The same with a driver that can read its pixels: the original stops.
    case(
        "rectnofill-getbits",
        dev("bgra", 0, wrap="32"),
        [draw(RECT_INT, None, None, fill=color(255), ftype="w")],
    )


def lines():
    c = Cycle(3)
    k = 0
    # Every path of two points, opaque and not.
    for name, p in TWO_POINT:
        for alpha in (255, 254, 128, 0):
            for ftype in "wn":
                if ftype == "n" and alpha != 255:
                    continue
                dname, d = c.dev()
                k += 1
                case(
                    "line-%s-a%d-%s-%s" % (name, alpha, ftype, dname),
                    d,
                    [draw(p, None, None, fill=color(alpha), ftype=ftype)],
                )
    # Matrices and options.
    for mname, m in MATRICES[1:]:
        for name, p in (("hline", HLINE), ("diag", DIAG), ("fracline", FRACLINE)):
            if name == ("hline", "diag", "fracline")[k % 3]:
                k += 1
                continue
            dname, d = c.dev()
            k += 1
            case(
                "linematrix-%s-%s-%s" % (mname, name, dname),
                d,
                [draw(p, m, None, fill=color((255, 128)[k % 2]), ftype="we"[k % 2])],
            )
    for flags in (ALIASED, FULL_COVER, ZERO_AREA, STROKE_TEXT, ADJUST_STROKE, RECT_AA, STROKE, TEXT, ZERO_AREA | ALIASED, STROKE_TEXT | ADJUST_STROKE):
        for name, p in (("hline", HLINE), ("diag", DIAG), ("vline", VLINE)):
            dname, d = c.dev()
            k += 1
            case(
                "lineopt-f%d-%s-%s" % (flags, name, dname),
                d,
                [draw(p, None, None, fill=color((255, 128, 255)[k % 3]), ftype="wen"[k % 3], flags=flags)],
            )
    # A graph state whose stroke is not seen: the line is still cosmetic.
    # One that is seen: the path is stroked, and, filled, has no area.
    for name, p in TWO_POINT:
        for stroke_alpha in (0, 128, 255):
            for ftype in "wn":
                if ftype == "n" and stroke_alpha != 0:
                    continue
                # A path that begins with a line is not filled by the
                # driver (see the head of this file).
                if name == "twolines" and ftype == "w" and stroke_alpha:
                    continue
                dname, d = c.dev()
                k += 1
                case(
                    "linegs-%s-s%d-%s-%s" % (name, stroke_alpha, ftype, dname),
                    d,
                    [draw(p, (None, (1, 0, 0, 1, 0.37, 0.61))[k % 2], gs(k % 3, k % 3, 10, (3, 1, 0)[k % 3]), fill=color((255, 128)[k % 2]), stroke=color(stroke_alpha), ftype=ftype)],
                )
    # Under a clip, with a backdrop and as a knockout group.
    for name, p in (("hline", HLINE), ("diag", DIAG)):
        for clip in (cliprect(2, 2, 9, 7), clipfill(BLOB)):
            for knockout in (0, 1):
                dname, d = c.dev(backdrop=("-", "r", "self")[k % 3])
                k += 1
                case(
                    "lineclip-%s-%d-k%d-%s" % (name, k, knockout, dname),
                    d,
                    ["knockout %d" % knockout, clip, draw(p, None, None, fill=color((255, 128)[k % 2]), ftype="w")],
                )
    # A driver that draws cosmetic lines itself: it gets the opaque ones.
    for name, p in TWO_POINT:
        for alpha in (255, 254):
            for mname, m in (("none", None), ("shear", (1, 0.3, 0.6, 1, -3, -1))):
                if alpha == 254 and m:
                    continue
                fmt, rbo = DEVS[k % 8]
                k += 1
                case(
                    "linecosmetic-%s-a%d-%s-%s%d" % (name, alpha, mname, fmt, rbo),
                    dev(fmt, rbo, wrap="16"),
                    [draw(p, m, None, fill=color(alpha), ftype="wn"[k % 2])],
                )


def zero_area():
    c = Cycle(5)
    k = 0
    # Every path, by both rules, aliased and not.
    for name, p in ZERO_AREA_PATHS:
        for ftype in "we":
            for flags in (0, ALIASED):
                if flags and ftype == "e":
                    continue
                dname, d = c.dev()
                k += 1
                case(
                    "zero-%s-%s-f%d-%s" % (name, ftype, flags, dname),
                    d,
                    [draw(p, None, None, fill=color((255, 128, 200)[k % 3]), ftype=ftype, flags=flags)],
                )
    # The alpha of the hairline is a quarter of that of the fill.
    for alpha in (0, 1, 3, 4, 7, 128, 254, 255):
        for name, p in (("return", RETURN), ("pal5", PAL5), ("foldv", FOLD_V), ("multi", MULTI)):
            dname, d = c.dev()
            k += 1
            case(
                "zeroalpha-%d-%s-%s" % (alpha, name, dname),
                d,
                [draw(p, None, None, fill=color(alpha), ftype="w")],
            )
    # Matrices: the simple line is put on the pixel grid by the device, the
    # other paths are stroked through the matrix.
    for mname, m in MATRICES[1:]:
        for name, p in (("return", RETURN), ("returnd", RETURN_D), ("pal5", PAL5), ("foldd", FOLD_D), ("multi", MULTI), ("zeroline2", ZEROLINE2)):
            if mname in ("tall", "nonuni", "far", "zeroab", "swap", "turn180", "turn270", "rot90", "big", "infm", "half") and name in ("pal5", "zeroline2", "foldd", "multi"):
                continue
            dname, d = c.dev()
            k += 1
            case(
                "zeromatrix-%s-%s-%s" % (mname, name, dname),
                d,
                [draw(p, m, None, fill=color((255, 128)[k % 2]), ftype="we"[k % 2], flags=(0, ALIASED)[k % 3 == 0])],
            )
    # The options with which paths without area are not looked for, and a
    # stroke.
    for flags in (STROKE, TEXT, STROKE | TEXT, FULL_COVER, ZERO_AREA, STROKE_TEXT, RECT_AA, ADJUST_STROKE):
        for name, p in (("return", RETURN), ("multi", MULTI), ("foldh", FOLD_H)):
            for g, stroke_alpha in ((None, 0), (gs(0, 0, 10, 2), 0), (gs(0, 0, 10, 2), 200)):
                if g and name == "foldh":
                    continue
                dname, d = c.dev()
                k += 1
                case(
                    "zeroopt-f%d-%s-%d-%s" % (flags, name, k, dname),
                    d,
                    [draw(p, None, g, fill=color((255, 128)[k % 2]), stroke=color(stroke_alpha), ftype="w", flags=flags)],
                )
    for name, p in (("return", RETURN), ("pal7", PAL7)):
        dname, d = c.dev()
        case("zeronofill-%s-%s" % (name, dname), d, [draw(p, None, None, fill=color(255), ftype="n")])
    # Under a clip, with a backdrop and as a knockout group.
    for name, p in (("return", RETURN), ("multi", MULTI), ("pal7", PAL7)):
        for clip in (cliprect(2, 2, 9, 7), clipfill(BLOB)):
            for knockout in (0, 1):
                dname, d = c.dev(backdrop=("-", "r", "self")[k % 3])
                k += 1
                case(
                    "zeroclip-%s-%d-k%d-%s" % (name, k, knockout, dname),
                    d,
                    ["knockout %d" % knockout, clip, draw(p, None, None, fill=color((255, 128)[k % 2]), ftype="w")],
                )
    # A driver whose type is 0: nothing is put on the pixel grid.
    for name, p in ZERO_AREA_PATHS[:23]:
        for mname, m in (("none", None), ("ident", (1, 0, 0, 1, 0, 0)), ("frac", (1, 0, 0, 1, 0.37, 0.61)), ("rot30", rot(30))):
            if m and name not in ("return", "returnd", "returnclosed", "pal5", "foldd", "multi"):
                continue
            fmt, rbo = DEVS[k % 8]
            k += 1
            case(
                "zerotype0-%s-%s-%s%d" % (name, mname, fmt, rbo),
                dev(fmt, rbo, wrap="8"),
                [draw(p, m, None, fill=color((255, 128)[k % 2]), ftype="w", flags=(0, ALIASED)[k % 2])],
            )


FILLSTROKE_PATHS = [
    ("quad", QUAD), ("tri", TRI), ("star", STAR), ("blob", BLOB), ("rect", RECT),
    ("rectint", RECT_INT), ("nested", NESTED_SAME), ("curve", CURVE), ("poly", POLYLINE),
    ("partial", PARTIAL), ("off", OFF), ("tiny", TINY), ("huge", HUGE),
    ("enormous", ENORMOUS), ("edge", EDGE), ("move", SINGLE_MOVE), ("moves", MOVES),
    ("nan", NANPATH), ("nan2", NANPATH2), ("open2", OPEN2), ("return", RETURN),
    ("hline", HLINE), ("zeroline", ZEROLINE), ("empty", []),
]


def fill_stroke():
    k = 0
    # Every format, with every kind of backdrop, at every alpha.
    for fmt, rbo in DEVS:
        for back in ("-", "r", "self"):
            for fill_alpha in (255, 128, 1):
                for stroke_alpha in (0, 1, 128, 254):
                    if (fill_alpha == 1) != (stroke_alpha == 1):
                        continue
                    if stroke_alpha == 254 and (k + len(back)) % 2:
                        k += 1
                        continue
                    name, p = FILLSTROKE_PATHS[k % 4]
                    k += 1
                    case(
                        "fillstroke-%s%d-%s-%d-%d-%s" % (fmt, rbo, back[0], fill_alpha, stroke_alpha, name),
                        dev(fmt, rbo, init=("c00000000" if k % 4 == 0 else None), backdrop=back),
                        [draw(p, None, gs(k % 3, k % 3, 10, (2, 1, 3.5)[k % 3]), fill=color(fill_alpha), stroke=color(stroke_alpha), ftype="we"[k % 2], flags=STROKE)],
                    )
    c = Cycle(2)
    # Every path, with and without a graph state.
    for name, p in FILLSTROKE_PATHS:
        for g in (None, gs(0, 0, 10, 2), gs(1, 1, 4, 5)):
            if g and g == (gs(0, 0, 10, 2), gs(1, 1, 4, 5))[k % 2] and name not in ("quad", "rect", "partial", "enormous", "nan"):
                k += 1
                continue
            dname, d = c.dev()
            k += 1
            case(
                "fillstrokepath-%s-%d-%s" % (name, k, dname),
                d,
                [draw(p, None, g, fill=color((255, 128)[k % 2]), stroke=color((128, 0, 254)[k % 3]), ftype="we"[k % 2], flags=STROKE)],
            )
    # Matrices.
    for mname, m in MATRICES[1:]:
        for name, p in (("quad", QUAD), ("blob", BLOB), ("rect", RECT)):
            if name == ("quad", "blob", "rect")[k % 3]:
                k += 1
                continue
            dname, d = c.dev()
            k += 1
            case(
                "fillstrokematrix-%s-%s-%s" % (mname, name, dname),
                d,
                [draw(p, m, gs(1, 1, 10, 2), fill=color((255, 128)[k % 2]), stroke=color(128), ftype="w", flags=STROKE)],
            )
    # Graph states: the widths and miter limits that the bounding box is
    # made from, and dashes.
    for width in (0, 0.3, 1, 4, 20, -2, NAN, INF, 1e10):
        for miter in (0, 1, 10, 1000, NAN):
            if (width in (-2, NAN, INF, 1e10)) and miter not in (10, NAN):
                continue
            dname, d = c.dev()
            k += 1
            case(
                "fillstrokegs-w%s-m%s-%s" % (width, miter, dname),
                d,
                [draw((QUAD, STAR)[k % 2], None, gs(0, k % 3, miter, width, 0.5, ((), (2, 1))[k % 2]), fill=color(200), stroke=color(128), ftype="w", flags=STROKE)],
            )
    # The other options, and an opaque stroke, which the driver draws.
    for flags in (STROKE | ALIASED, STROKE | FULL_COVER, STROKE | TEXT, STROKE | STROKE_TEXT, STROKE | ZERO_AREA, STROKE | RECT_AA, STROKE | ADJUST_STROKE):
        for stroke_alpha in (128, 255):
            dname, d = c.dev(backdrop=("-", "r")[k % 2])
            k += 1
            case(
                "fillstrokeopt-f%d-%d-%s" % (flags, stroke_alpha, dname),
                d,
                [draw((QUAD, BLOB, RECT)[k % 3], None, gs(1, 1, 10, 2), fill=color((255, 128)[k % 2]), stroke=color(stroke_alpha), ftype="w", flags=flags)],
            )
    for fill_alpha, ftype in ((0, "w"), (128, "n"), (255, "n")):
        for stroke_alpha in (128, 255):
            dname, d = c.dev()
            k += 1
            case(
                "fillstrokenot-%d-%s-%d-%s" % (fill_alpha, ftype, stroke_alpha, dname),
                d,
                [draw(QUAD, None, gs(1, 1, 10, 2), fill=color(fill_alpha), stroke=color(stroke_alpha), ftype=ftype, flags=STROKE)],
            )
    # Under a clip, as a knockout group, twice.
    for fmt, rbo in DEVS:
        for clip in (cliprect(2, 2, 9, 7), clipfill(BLOB), clipfill(OFF)):
            for knockout in (0, 1):
                k += 1
                case(
                    "fillstrokeclip-%s%d-%d-k%d" % (fmt, rbo, k, knockout),
                    dev(fmt, rbo, backdrop=("-", "r", "self")[k % 3]),
                    [
                        "knockout %d" % knockout,
                        clip,
                        draw(QUAD, None, gs(1, 1, 10, 2), fill=color(200), stroke=color(128), ftype="w", flags=STROKE),
                        draw(TRI, (1, 0, 0, 1, 0.37, 0.61), None, fill=color(128), ftype="e", flags=STROKE),
                    ],
                )
    # Drivers that answer differently: one that cannot read its pixels, one
    # that says it has no alpha, one that says it is a mask.
    for fmt, rbo in DEVS:
        for wrap in (0, 1, 64, 128):
            k += 1
            case(
                "fillstrokewrap-%s%d-w%d" % (fmt, rbo, wrap),
                dev(fmt, rbo, wrap=str(wrap)),
                [draw((QUAD, STAR)[k % 2], None, gs(1, 1, 10, 2), fill=color(200), stroke=color(128), ftype="w", flags=STROKE)],
            )


def plain():
    """What the device hands to the driver as it is."""
    c = Cycle(1)
    k = 0
    for name, p in (("tri", TRI), ("star", STAR), ("blob", BLOB), ("nested", NESTED_SAME), ("open2", OPEN2), ("poly", POLYLINE), ("curve", CURVE)):
        for g, fill_alpha, stroke_alpha, ftype in (
            (None, 255, 0, "w"),
            (None, 128, 0, "e"),
            (gs(0, 0, 10, 2), 0, 255, "n"),
            (gs(1, 1, 10, 3, 0.5, (2, 1)), 0, 128, "n"),
            (gs(2, 2, 10, 1.5), 200, 255, "w"),
            (gs(0, 1, 10, 2.5), 128, 128, "e"),
            (gs(0, 0, 10, 0), 255, 255, "w"),
        ):
            dname, d = c.dev()
            k += 1
            case(
                "plain-%s-%d-%s" % (name, k, dname),
                d,
                [draw(p, (None, rot(30), (1, 0, 0, -1, 0, 12))[k % 3], g, fill=color(fill_alpha), stroke=color(stroke_alpha), ftype=ftype)],
            )
    for flags in (ALIASED, FULL_COVER, ZERO_AREA, STROKE_TEXT, ADJUST_STROKE, RECT_AA, TEXT, TEXT | ALIASED, STROKE_TEXT | TEXT, FULL_COVER | ALIASED):
        for name, p in (("tri", TRI), ("blob", BLOB)):
            for g, fill_alpha, stroke_alpha, ftype in ((None, 200, 0, "w"), (gs(1, 1, 10, 2), 0, 200, "n"), (gs(0, 0, 10, 2), 255, 255, "e")):
                if g and (name == "blob") == (k % 2 == 0):
                    k += 1
                    continue
                dname, d = c.dev()
                k += 1
                case(
                    "plainopt-f%d-%s-%d-%s" % (flags, name, k, dname),
                    d,
                    [draw(p, None, g, fill=color(fill_alpha), stroke=color(stroke_alpha), ftype=ftype, flags=flags)],
                )
    # Group knockout, which the device hands on.
    for fmt, rbo in DEVS:
        for back in ("-", "r", "self"):
            for knockout in (0, 1):
                k += 1
                case(
                    "knockout-%s%d-%s-k%d" % (fmt, rbo, back[0], knockout),
                    dev(fmt, rbo, init=("c00000000" if k % 4 == 0 else None), backdrop=back),
                    [
                        "knockout %d" % knockout,
                        draw(TRI, None, gs(1, 1, 10, 3), fill=color(200), stroke=color((128, 255)[k % 2]), ftype="w", flags=(0, FULL_COVER)[k % 2]),
                        draw(POLYLINE, None, gs(0, 0, 10, 2, 0, (2, 1)), stroke=color(128), ftype="n"),
                        "knockout %d" % (1 - knockout),
                        draw(STAR, None, None, fill=color(128), ftype="e"),
                    ],
                )
    # Devices of one pixel and of one bit per pixel (which the original
    # does not make: it stops).
    for fmt, rbo in DEVS:
        for w, h in ((1, 1), (1, 9), (9, 1)):
            case(
                "small-%s%d-%dx%d" % (fmt, rbo, w, h),
                dev(fmt, rbo, w=w, h=h),
                [
                    draw(TRI, None, gs(1, 1, 10, 2), fill=color(200), stroke=color(128), ftype="w", flags=STROKE),
                    draw(RECT_INT, None, None, fill=color(128), ftype="w"),
                    draw(HLINE, None, None, fill=color(255), ftype="w"),
                    draw(RETURN_V, None, None, fill=color(255), ftype="w"),
                    cliprect(0, 0, 5, 5),
                    "setdibits %s -1 -1" % src("bgr", 4, 4),
                ],
            )
    for fmt in ("mask1", "rgb1", "rgb1p"):
        case("onebit-%s" % fmt, dev(fmt, 0), [draw(TRI, None, None, fill=color(255), ftype="w")])


def paint(k):
    return [
        fillrect(0, 0, 16, 12, color(ALPHAS[1 + k % 4])),
        draw(QUAD, None, gs(1, 1, 10, 2), fill=color(180), stroke=color(255), ftype="w"),
        "setdibits %s %d %d" % (src(("bgr", "bgra", "rgb8p")[k % 3], 7, 5), 1 + k % 9, 2 + k % 6),
    ]


def clips():
    c = Cycle(4)
    k = 0
    # SetClip_Rect.
    for name, (l, t, r, b) in (
        ("in", (3, 2, 12, 9)), ("all", (0, 0, 16, 12)), ("over", (-5, -5, 30, 30)),
        ("part", (-4, -3, 9, 6)), ("out", (20, 20, 30, 30)), ("empty", (5, 5, 5, 9)),
        ("inverted", (12, 9, 3, 2)), ("invertedx", (12, 2, 3, 9)), ("one", (7, 5, 8, 6)),
        ("huge", (-2147483648, -2147483648, 2147483647, 2147483647)),
        ("far", (2000000000, 2000000000, 2100000000, 2100000000)),
        ("big", (-40000, -40000, 40000, 40000)),
    ):
        for n in range(2):
            dname, d = c.dev()
            k += 1
            case("cliprect-%s-%d-%s" % (name, n, dname), d, [cliprect(l, t, r, b)] + paint(k))
    # SetClip_PathFill: rectangles keep the clip a box, other paths give it
    # a mask.
    shapes = [
        ("rect", RECT_INT, None), ("rectfrac", RECT, None),
        ("rectflip", RECT, (1, 0, 0, -1, 0, 12)), ("rectturn", RECT, (0, 1, -1, 0, 14, -1)),
        ("rectrot", RECT, rot(30)), ("tri", TRI, None), ("star", STAR, None),
        ("blob", BLOB, (0.5, 0, 0, 0.5, 4, 3)), ("off", OFF, None), ("empty", [], None),
        ("move", SINGLE_MOVE, None), ("nan", NANPATH, None), ("huge", HUGE, None),
        ("return", RETURN, None), ("hline", HLINE, None),
    ]
    for name, p, m in shapes:
        for ftype, flags in (("w", 0), ("e", 0), ("w", ALIASED), ("n", 0)):
            if (flags or ftype == "n") and name not in ("rect", "tri", "star"):
                continue
            dname, d = c.dev()
            k += 1
            case("clipfill-%s-%s-f%d-%s" % (name, ftype, flags, dname), d, [clipfill(p, m, ftype, flags)] + paint(k))
    # SetClip_PathStroke.
    for name, p in (("poly", POLYLINE), ("tri", TRI), ("hline", HLINE), ("blob", BLOB), ("move", SINGLE_MOVE), ("empty", []), ("zeroline", ZEROLINE), ("off", OFF)):
        for g, m in (
            (gs(0, 0, 10, 2), None),
            (gs(1, 1, 10, 3, 0.5, (2, 1)), None),
            (gs(2, 2, 10, 1.5), (1.2, 0.2, -0.3, 0.9, 1, 1)),
        ):
            dname, d = c.dev()
            k += 1
            case("clipstroke-%s-%d-%s" % (name, k, dname), d, [clipstroke(p, m, g)] + paint(k))
    # SetBaseClip, which the clip box of the device does not follow until
    # the state is restored.
    for name, (l, t, r, b) in (("in", (3, 2, 12, 9)), ("over", (-5, -5, 30, 30)), ("out", (20, 20, 30, 30)), ("inverted", (12, 9, 3, 2)), ("part", (-4, -3, 9, 6))):
        for n in range(3):
            dname, d = c.dev(wrap=("-", "512", "768")[k % 3])
            k += 1
            calls = ["baseclip %d %d %d %d" % (l, t, r, b)] + paint(k)
            if n == 1:
                calls += ["restore 0"] + paint(k + 1)
            if n == 2:
                calls += ["save", clipfill(TRI)] + paint(k + 1) + ["restore 0"] + paint(k + 2) + ["restore 1"] + paint(k + 3)
            case("baseclip-%s-%d-%d-%s" % (name, n, k % 3, dname), d, calls)
    # Nested clips, saved and restored.
    nest = [
        ("rect", cliprect(4, 3, 11, 9)),
        ("rect2", cliprect(6, 1, 15, 11)),
        ("tri", clipfill(TRI)),
        ("star", clipfill(STAR, None, "e")),
        ("stroke", clipstroke(POLYLINE, None, gs(1, 1, 10, 4))),
        ("off", clipfill(OFF)),
    ]
    for aname, a in nest:
        for bname, b in nest:
            for keep in (0, 1):
                dname, d = c.dev()
                k += 1
                if (aname == "off" or bname == "off" or (k + len(aname)) % 3 == 0) and keep:
                    continue
                case(
                    "clipnest-%s-%s-k%d-%s" % (aname, bname, keep, dname),
                    d,
                    [a, "save", b]
                    + paint(k)
                    + ["restore %d" % keep]
                    + paint(k + 1)
                    + ["restore 0"]
                    + paint(k + 2)
                    + ["restore 1", fillrect(1, 1, 15, 11, color(128))],
                )
    # StateRestorer, nested, ended and left open.
    for aname, a in nest[:5]:
        for bname, b in nest[1:4]:
            for n in range(2):
                dname, d = c.dev()
                k += 1
                calls = ["scope", a] + paint(k) + ["scope", b] + paint(k + 1) + ["endscope"] + paint(k + 2)
                if n:
                    calls += ["endscope"] + paint(k + 3)
                else:
                    calls += ["save", b]
                case("scope-%s-%s-%d-%s" % (aname, bname, n, dname), d, calls)
    # Saving without a clip, restoring more often than saving.
    for fmt, rbo in DEVS:
        k += 1
        case(
            "clipstack-%s%d" % (fmt, rbo),
            dev(fmt, rbo),
            ["restore 0", "save", "save", clipfill(TRI), "save", cliprect(4, 3, 11, 9)]
            + paint(k)
            + ["restore 1"]
            + paint(k + 1)
            + ["restore 0", "restore 0"]
            + paint(k + 2)
            + ["restore 0", "restore 1", fillrect(2, 2, 14, 10, color(90))],
        )


def fillrects():
    rects_ = [(2, 2, 9, 7), (-3, -2, 5, 4), (10, 8, 30, 30), (5, 5, 5, 9), (12, 9, 4, 3), (-100000, -100000, 100000, 100000), (20, 20, 30, 30)]
    for fmt, rbo in DEVS:
        for alpha in ALPHAS:
            for clip in ("none", "rect", "mask"):
                if clip != "none" and alpha in (0, 254, 1):
                    continue
                calls = []
                if clip == "rect":
                    calls.append(cliprect(4, 3, 11, 9))
                elif clip == "mask":
                    calls.append(clipfill(BLOB))
                for l, t, r, b in rects_:
                    calls.append(fillrect(l, t, r, b, color(alpha)))
                case(
                    "fillrect-%s%d-a%d-%s" % (fmt, rbo, alpha, clip),
                    dev(fmt, rbo, init=("c00000000" if fmt == "bgra" and alpha == 128 else None)),
                    calls,
                )


def getdibits():
    k = 0
    spots = [(0, 0), (3, 2), (-2, -3), (9, 7), (30, 30), (-40, 0)]
    for fmt, rbo in DEVS:
        for back in ("-", "r", "self"):
            for kind in ("bgr", "bgrx", "bgra", "mask8", "rgb8", "rgb8p", "mask1"):
                # The original stops in a CHECK for most destinations of one
                # bit per pixel: a few of those will do.
                if kind == "mask1" and fmt != "bgr":
                    continue
                if back != "-" and kind in ("rgb8", "rgb8p", "mask1"):
                    continue
                if back == "self" and (k + rbo) % 2:
                    k += 1
                    continue
                left, top = spots[k % 6]
                w, h = ((8, 6), (12, 8), (5, 14))[k % 3]
                k += 1
                case(
                    "getdibits-%s%d-%s-%s" % (fmt, rbo, back[0], kind),
                    dev(fmt, rbo, backdrop=back, w=12, h=8),
                    [draw(TRI, None, None, fill=color(200), ftype="w"), cliprect(1, 1, 6, 6), "getdibits %s %d %d" % (src(kind, w, h), left, top)],
                )
        # A driver that cannot read its pixels.
        case(
            "getdibits-%s%d-nobits" % (fmt, rbo),
            dev(fmt, rbo, w=12, h=8, wrap="1"),
            ["getdibits %s 1 1" % src("bgra", 8, 6)],
        )
    # CreateCompatibleBitmap.
    for fmt, rbo in DEVS:
        for wrap in ("-", "0", "64", "128"):
            if wrap in ("64", "128") and rbo:
                continue
            case(
                "compat-%s%d-w%s" % (fmt, rbo, wrap),
                dev(fmt, rbo, w=5, h=3, wrap=wrap),
                ["compat 7 4", "compat 0 4", "compat 3 0", "compat -2 5", "compat 1 1", "compat 100000 100000"],
            )


def clip_calls(clip):
    if clip == "rect":
        return [cliprect(4, 3, 11, 9)]
    if clip == "mask":
        return [clipfill(BLOB)]
    if clip == "empty":
        return [clipfill(OFF)]
    if clip == "base":
        # The clip box of the device is not that of the driver here.
        return ["baseclip 2 1 9 8"]
    return []


CLIPKINDS = ("none", "rect", "mask", "none", "base", "empty", "none", "mask")


def base_wrap(clip, wrap=0):
    """The driver for a case with the clip `clip`: with a base clip, one
    whose SetBaseClip() clips (and that writes down its calls)."""
    if clip == "base":
        return str(wrap | 512 | 256)
    return str(wrap) if wrap else "-"


def setdibits():
    k = 0
    spots = ((0, 0), (3, 2), (-4, -3), (11, 9), (16, 0), (0, -20), (-6, 5))
    # SetDIBits.
    for fmt, rbo in DEVS:
        for kind in SOURCES:
            for n in range(1):
                clip = CLIPKINDS[k % 8]
                w, h = ((10, 8), (16, 12), (7, 15), (1, 1))[k % 4]
                left, top = spots[k % 7]
                k += 1
                case(
                    "setdibits-%s%d-%s-%d-%s" % (fmt, rbo, kind, n, clip),
                    dev(fmt, rbo, init=("c00000000" if k % 5 == 0 else None), wrap=base_wrap(clip)),
                    clip_calls(clip) + ["setdibits %s %d %d" % (src(kind, w, h), left, top)],
                )
    # SetDIBitsWithBlend: every blend mode.
    for blend in range(16):
        for fmt, rbo in DEVS:
            kind = COLOR_SOURCES[(blend + k) % 7]
            clip = CLIPKINDS[k % 8]
            w, h = ((10, 8), (16, 12), (7, 15))[k % 3]
            left, top = spots[k % 7]
            k += 1
            case(
                "setblend-%s%d-%s-b%d-%s" % (fmt, rbo, kind, blend, clip),
                dev(fmt, rbo, init=("c00000000" if k % 5 == 0 else None), wrap=base_wrap(clip)),
                clip_calls(clip) + ["setblend %s %d %d %d" % (src(kind, w, h), left, top, blend)],
            )
    # Drivers that do not blend or take no images with alpha: the device
    # composes over what it reads back.
    for wrap in (2, 4, 6, 1 | 2, 1 | 4, 0):
        for fmt, rbo in DEVS:
            for kind in (("bgra", "bgr"), ("bgra", "rgb8p"), ("bgrx", "bgra"))[k % 3]:
                for blend in (0, 1 + k % 11, 12 + k % 4):
                    if wrap in (3, 5, 0) and (blend == 0) == (k % 2 == 0):
                        k += 1
                        continue
                    clip = CLIPKINDS[k % 8]
                    w, h = ((10, 8), (16, 12), (7, 15))[k % 3]
                    left, top = spots[k % 7]
                    k += 1
                    case(
                        "setwrap%d-%s%d-%s-b%d-%d-%s" % (wrap, fmt, rbo, kind, blend, k, clip),
                        dev(fmt, rbo, init=("c00000000" if k % 5 == 0 else None), wrap=base_wrap(clip, wrap | (256 if k % 2 else 0))),
                        clip_calls(clip) + ["setblend %s %d %d %d" % (src(kind, w, h), left, top, blend)],
                    )


def stretches():
    k = 0
    places = (
        (0, 0, 16, 12),
        (2, 1, 11, 9),
        (14, 10, -12, -8),
        (-5, -4, 30, 25),
        (1, 11, 13, -10),
        (15, 1, -14, 9),
        (3, 3, 4, 3),
        (3, 3, 0, 5),
        (40, 40, 5, 5),
        (2, 2, 9, 0),
    )
    # StretchDIBits.
    for fmt, rbo in DEVS:
        for kind in SOURCES:
            for n in range(1):
                clip = CLIPKINDS[k % 8]
                sw, sh = ((5, 4), (30, 20), (16, 3), (9, 9))[k % 4]
                left, top, dw, dh = places[k % 10]
                if k % 5 == 4:
                    dw, dh = sw, sh
                k += 1
                case(
                    "stretch-%s%d-%s-%d-%s" % (fmt, rbo, kind, n, clip),
                    dev(fmt, rbo, init=("c00000000" if k % 5 == 0 else None), wrap=base_wrap(clip)),
                    clip_calls(clip) + ["stretch %s %d %d %d %d" % (src(kind, sw, sh), left, top, dw, dh)],
                )
    # StretchDIBitsWithFlagsAndBlend.
    for fmt, rbo in DEVS:
        for kind in SOURCES:
            for n in range(2):
                if n and (k + rbo) % 3:
                    k += 1
                    continue
                clip = CLIPKINDS[k % 8]
                sw, sh = ((5, 4), (30, 20), (16, 3), (9, 9))[k % 4]
                left, top, dw, dh = places[k % 10]
                opts = (0, 1, 2, 4, 8, 3)[k % 6]
                blend = 0 if k % 3 else (1 + k % 15)
                k += 1
                case(
                    "stretchblend-%s%d-%s-%d-%s" % (fmt, rbo, kind, n, clip),
                    dev(fmt, rbo, init=("c00000000" if k % 5 == 0 else None), wrap=base_wrap(clip)),
                    clip_calls(clip) + ["stretchblend %s %d %d %d %d %d %d" % (src(kind, sw, sh), left, top, dw, dh, opts, blend)],
                )


def masks():
    k = 0
    spots = ((0, 0), (3, 2), (-4, -3), (11, 9), (16, 0), (-6, 5))
    places = ((0, 0, 16, 12), (2, 1, 11, 9), (14, 10, -12, -8), (-5, -4, 30, 25), (1, 11, 13, -10), (3, 3, 0, 5), (40, 40, 5, 5))
    for fmt, rbo in DEVS:
        for kind in MASK_SOURCES + [("bgr", "bgra", "rgb8p")[k % 3]]:
            for n in range(2 if kind in MASK_SOURCES else 1):
                clip = CLIPKINDS[k % 8]
                w, h = ((10, 8), (16, 12), (7, 15), (5, 4))[k % 4]
                left, top = spots[k % 6]
                pl, pt, dw, dh = places[k % 7]
                opts = (0, 1, 2, 4, 8, 3)[k % 6]
                alpha = ALPHAS[k % 5]
                k += 1
                init = "c00000000" if k % 5 == 0 else None
                case(
                    "setmask-%s%d-%s-%d-%s" % (fmt, rbo, kind, n, clip),
                    dev(fmt, rbo, init=init, wrap=base_wrap(clip)),
                    clip_calls(clip) + ["setmask %s %d %d %s" % (src(kind, w, h), left, top, color(alpha))],
                )
                case(
                    "stretchmask-%s%d-%s-%d-%s" % (fmt, rbo, kind, n, clip),
                    dev(fmt, rbo, init=init, wrap=base_wrap(clip)),
                    clip_calls(clip) + ["stretchmask %s %d %d %d %d %s" % (src(kind, w, h), pl, pt, dw, dh, color(alpha))],
                )
                case(
                    "stretchmaskflags-%s%d-%s-%d-%s" % (fmt, rbo, kind, n, clip),
                    dev(fmt, rbo, init=init, wrap=base_wrap(clip)),
                    clip_calls(clip) + ["stretchmaskflags %s %d %d %d %d %s %d" % (src(kind, w, h), pl, pt, dw, dh, color(alpha), opts)],
                )


IMAGE_MATRICES = [
    # The image is only scaled and mirrored: the driver stretches it.
    ("full", (16, 0, 0, -12, 0, 12)),
    ("part", (11, 0, 0, -9, 2, 10.5)),
    ("up", (9, 0, 0, 7, 3, 2)),
    ("flipx", (-12, 0, 0, -8, 14, 10)),
    ("frac", (10.4, 0, 0, -7.3, 2.3, 9.6)),
    ("over", (30, 0, 0, -25, -5, 20)),
    ("slight", (12, 0.3, 0.4, -9, 2, 10)),
    ("tinyw", (0.4, 0, 0, -9, 5, 10)),
    ("off", (10, 0, 0, -8, 40, 60)),
    # Turned by a quarter: stretched into columns.
    ("bc", (0, 9, 11, 0, 2, 1)),
    ("-b-c", (0, -9, -11, 0, 14, 11)),
    ("skew", (0.2, 9, -11, 0.1, 13.5, 1.2)),
    # Turned or sheared: transformed.
    ("rot30", (10 * math.cos(math.radians(30)), 10 * math.sin(math.radians(30)), 8 * math.sin(math.radians(30)), -8 * math.cos(math.radians(30)), 3, 6)),
    ("shearx", (10, 0, 4, -8, 1, 10)),
    ("rot135", (-7, 7, 6, 6, 8, -1)),
    ("singular", (8, 4, 4, 2, 2, 2)),
]


def images():
    k = 0
    alphas = (1.0, 0.5, 1.0, 0.0, 0.999, 1.0, 0.25, 1.0, 0.5, 1.0, 2.0)
    for fmt, rbo in DEVS:
        for kind in SOURCES:
            for mname, m in IMAGE_MATRICES:
                if (k + len(mname)) % 7 and not (mname == "full" and k % 2):
                    k += 1
                    continue
                clip = CLIPKINDS[k % 8]
                sw, sh = ((5, 4), (30, 20), (16, 3), (9, 9))[k % 4]
                opts = (0, 1, 2, 4, 8, 3)[k % 6]
                alpha = alphas[k % 11]
                # Under a mask the original multiplies every byte of the
                # mask by the alpha and converts the product to a byte:
                # undefined in C++ above 255, so not with an alpha above 1.
                if clip == "mask" and alpha > 1:
                    alpha = 0.75
                k += 1
                if k % 3:
                    call = "start %s %s %s %s %d %d" % (src(kind, sw, sh), f(alpha), color(ALPHAS[1 + k % 4]), matrix(m), opts, k % 2)
                else:
                    call = "startblend %s %s %s %s %d %d %d" % (src(kind, sw, sh), f(alpha), color(ALPHAS[1 + k % 4]), matrix(m), opts, k % 2, k % 16)
                case(
                    "image-%s%d-%s-%s-%s" % (fmt, rbo, kind, mname, clip),
                    dev(fmt, rbo, init=("c00000000" if k % 5 == 0 else None), wrap=base_wrap(clip)),
                    clip_calls(clip) + [call],
                )
    # An image after the clip has changed, and two.
    for fmt, rbo in DEVS:
        case(
            "imageclips-%s%d" % (fmt, rbo),
            dev(fmt, rbo),
            [
                clipfill(BLOB),
                "scope",
                cliprect(4, 3, 11, 9),
                "start %s %s %s %s 0 0" % (src("bgra", 9, 9), f(1.0), color(255), matrix(IMAGE_MATRICES[0][1])),
                "endscope",
                "startblend %s %s %s %s 0 1 3" % (src("mask8", 9, 9), f(0.5), color(200), matrix(IMAGE_MATRICES[9][1])),
            ],
        )


COLORS = [
    ("t", col("t")),
    ("gray", col("g", 0.5)),
    ("black", col("g", 0.0)),
    ("white", col("g", 1.0)),
    ("red", col("r", 1.0, 0.0, 0.0)),
    ("rgb", col("r", 0.2, 0.6, 0.9)),
    ("rgbout", col("r", 1.5, -0.2, 0.5)),
    ("rgbnan", col("r", NAN, 0.5, INF)),
    ("cmyk", col("c", 0.1, 0.7, 0.3, 0.2)),
    ("cmykfull", col("c", 1.0, 1.0, 1.0, 1.0)),
    ("cmykout", col("c", 0.5, 1.2, -0.5, 0.0)),
    ("grayout", col("g", 1.7)),
    ("graynan", col("g", NAN)),
]


def helpers():
    c = Cycle(6)
    k = 0
    some = [m for m in MATRICES if m[0] in ("none", "ident", "frac", "flipy", "turn90", "rot30", "scale2", "half", "zero", "nanm")]
    # DrawFillRect, with a colour reference and with a colour.
    for rname, (l, t, r, b) in RECTS:
        for n in range(2):
            mname, m = some[k % len(some)] if n else ("none", None)
            dname, d = c.dev()
            k += 1
            # A CFX_FloatRect has its bottom below its top in user space;
            # both ways round are tried.
            rect = frect(l, t, r, b) if k % 2 else frect(l, b, r, t)
            case(
                "drawfillrect-%s-%s-%s" % (rname, mname, dname),
                d,
                ["drawfillrect %s %s %s" % (matrix(m), rect, color(ALPHAS[1 + k % 4]))],
            )
    for cname, cspec in COLORS:
        for transparency in (255, 128, 0, 1, 256, -1, 1000):
            if transparency in (256, -1, 1000) and cname not in ("gray", "rgb", "cmyk"):
                continue
            dname, d = c.dev()
            k += 1
            case(
                "drawfillrectcolor-%s-%d-%s" % (cname, transparency, dname),
                d,
                ["drawfillrectcolor %s %s %s %d" % (matrix(some[k % len(some)][1]), frect(3.25, 2.5, 12.75, 9.5) if k % 2 else frect(4, 3, 11, 9), cspec, transparency)],
            )
    # DrawStrokeRect.
    for rname in ("int", "frac", "tinyw", "zerow", "inverted", "neg", "over", "off", "big", "nan"):
        l, t, r, b = dict(RECTS)[rname]
        for width in (0, 0.5, 1, 2.5, 6, -1, NAN):
            if width in (-1, NAN, 6, 0.5) and rname not in ("int", "frac"):
                continue
            dname, d = c.dev()
            k += 1
            case(
                "drawstrokerect-%s-w%s-%s" % (rname, width, dname),
                d,
                ["drawstrokerect %s %s %s %s" % (matrix(some[1 + k % (len(some) - 1)][1]), frect(l, t, r, b), color(ALPHAS[k % 5]), f(width))],
            )
    # DrawStrokeLine.
    for name, p in TWO_POINT:
        for width in (0, 1, 3.5):
            for alpha in (255, 128, 0):
                if alpha == 0 and width != 1:
                    continue
                if alpha == 128 and name not in ("hline", "diag", "fracline", "zeroline"):
                    continue
                if width == 3.5 and name in ("twomoves", "twolines", "movebez", "offline", "infline", "closedline"):
                    continue
                dname, d = c.dev()
                k += 1
                case(
                    "drawstrokeline-%s-w%s-a%d-%s" % (name, width, alpha, dname),
                    d,
                    ["drawstrokeline %s %s %s %s %s %s %s" % (matrix(some[k % len(some)][1]), f(p[0][1]), f(p[0][2]), f(p[1][1]), f(p[1][2]), color(alpha), f(width))],
                )
    # DrawBorder: every style.
    for style in range(5):
        for width in (0, -1, 0.5, 1, 2, 3.5, 8, NAN):
            for n in range(4):
                if width in (0, -1, NAN) and n:
                    continue
                if n == 1 and style % 2:
                    continue
                rname = ("int", "frac", "neg", "over", "tinyw", "inverted", "zerow")[k % 7]
                l, t, r, b = dict(RECTS)[rname]
                dname, d = c.dev(backdrop=("-", "r")[k % 2])
                transparency = (255, 128, 255, 0, 200)[k % 5]
                k += 1
                case(
                    "drawborder-s%d-w%s-%d-%s-%s" % (style, width, n, rname, dname),
                    d,
                    [
                        "drawborder %s %s %s %s %s %s %d %d"
                        % (
                            matrix(some[k % len(some)][1] if n > 1 else None),
                            frect(l, t, r, b) if n % 2 else frect(l, b, r, t),
                            f(width),
                            COLORS[k % len(COLORS)][1],
                            COLORS[(k + 4) % len(COLORS)][1],
                            COLORS[(k + 7) % len(COLORS)][1],
                            style,
                            transparency,
                        )
                    ],
                )
    # DrawFillArea.
    areas = [
        ("one", [(5, 5)]),
        ("two", [(2, 6), (14, 6)]),
        ("twodiag", [(1, 1), (15, 11)]),
        ("tri", [(2, 1.5), (14, 3), (6.5, 11)]),
        ("quad", [(3, 2), (13, 4), (12, 10), (2, 8)]),
        ("rect", [(4, 9), (4, 3), (11, 3), (11, 9)]),
        ("rect5", [(4, 9), (4, 3), (11, 3), (11, 9), (4, 9)]),
        ("return", [(3, 6), (12, 6), (3, 6)]),
        ("pal5", [(2, 3), (7, 3), (12, 8), (7, 3), (2, 3)]),
        ("bow", [(2, 2), (13, 10), (13, 2), (2, 10)]),
        ("nan", [(2, 2), (NAN, 5), (12, 9)]),
        ("huge", [(-1e9, -1e9), (1e9, -1e9), (0, 1e9)]),
    ]
    for name, points in areas:
        for n in range(3):
            mname, m = (("ident", (1, 0, 0, 1, 0, 0)), ("frac", (1, 0, 0, 1, 0.37, 0.61)), ("rot30", rot(30)))[n]
            dname, d = c.dev()
            k += 1
            case(
                "drawfillarea-%s-%s-%s" % (name, mname, dname),
                d,
                ["drawfillarea %s %s %s" % (matrix(m), ";".join("%s:%s" % (f(x), f(y)) for x, y in points), color((255, 128, 254)[k % 3]))],
            )
    # DrawShadow.
    shadows = [
        ("in", (3, 2, 12, 9)),
        ("frac", (3.25, 2.5, 12.75, 9.6)),
        ("thin", (3, 5, 12, 6)),
        ("flat", (3, 5, 12, 5)),
        ("lessthanone", (3, 5, 12, 5.9)),
        ("inverted", (3, 9, 12, 2)),
        ("over", (-5, -4, 30, 25)),
        ("off", (20, 20, 30, 30)),
        ("nan", (3, NAN, 12, 9)),
        ("nantop", (3, 2, 12, NAN)),
        ("tall", (6, -40, 9, 60)),
    ]
    for name, (l, b, r, t) in shadows:
        for transparency, start, end in ((255, 0, 255), (128, 200, 50), (255, 100, 100), (0, 0, 255), (255, -300, 700), (300, 0, 100000)):
            if (start, end) in ((-300, 700), (0, 100000)) and name not in ("in", "frac", "over"):
                continue
            dname, d = c.dev()
            k += 1
            case(
                "drawshadow-%s-%d-%d-%d-%s" % (name, transparency, start, end, dname),
                d,
                ["drawshadow %s %s %d %d %d" % (matrix(some[1 + k % 7][1]), frect(l, b, r, t), transparency, start, end)],
            )


def misc():
    for fmt, rbo in DEVS:
        for back in ("-", "r", "self"):
            for wrap in ("-", "0", "255"):
                if wrap != "-" and (back == "r" or rbo):
                    continue
                case("caps-%s%d-%s-w%s" % (fmt, rbo, back[0], wrap), dev(fmt, rbo, backdrop=back, w=5, h=3, wrap=wrap), ["caps"])
        for n, alpha in enumerate((0.0, 0.5, 1.0, 0.25)):
            case(
                "mulalpha-%s%d-%d" % (fmt, rbo, n),
                dev(fmt, rbo),
                [cliprect(2, 2, 9, 7), "mulalpha %s" % f(alpha), "caps", "compat 3 2", draw(TRI, None, None, fill=color(128), ftype="w"), "setdibits %s 1 1" % src("bgra", 6, 6)],
            )
        for kind, w, h in (("mask8", 16, 12), ("mask8", 8, 6), ("bgra", 16, 12), ("mask1", 16, 12)):
            case(
                "mulmask-%s%d-%s-%d" % (fmt, rbo, kind, w),
                dev(fmt, rbo),
                ["mulmask %s" % src(kind, w, h), "caps", draw(QUAD, None, gs(1, 1, 10, 2), fill=color(200), stroke=color(128), ftype="w", flags=STROKE)],
            )
        for alpha in (0, 128, 255):
            case(
                "clear-%s%d-%d" % (fmt, rbo, alpha),
                dev(fmt, rbo),
                [cliprect(2, 2, 9, 7), "clear %s" % color(alpha), draw(TRI, None, None, fill=color(128), ftype="w")],
            )
    flips = [(16, 12, 0, 0), (10.5, 7.25, 2.5, -3.75), (0, 0, 0, 0), (-4, -3, 100, 200), (NAN, 1, 2, 3), (INF, INF, -INF, 5), (1e30, 1e30, 1e30, 1e30), (3, 3e38, 0, 3e38)]
    case("flip", dev("mask8", 0, w=1, h=1), ["flip %s %s %s %s" % tuple(f(v) for v in flip) for flip in flips])


def random_scripts():
    """Calls in a row on one device."""

    def rand_matrix():
        return R.choice(SOME_MATRICES)[1]

    def rand_gs():
        if R.random() < 0.3:
            return None
        return gs(R.randrange(3), R.randrange(3), R.choice((1, 4, 10)), R.choice((0, 0.5, 1, 2, 3.5)), R.choice((0, 0.5)), R.choice(((), (), (2, 1), (1, 3, 2))))

    def rand_alpha():
        return R.choice(ALPHAS + [255, 255, 128, 200])

    def rand_path():
        kind = R.randrange(6)
        if kind == 0:
            l, t, r, b = R.choice(RECTS[:19])[1]
            return rect_path(l, t, r, b, R.choice(("closed", "closed", "five", "ccw")))
        if kind == 1:
            return R.choice(TWO_POINT[:9])[1]
        if kind == 2:
            return R.choice(ZERO_AREA_PATHS[:23])[1]
        return R.choice((TRI, QUAD, STAR, BLOB, NESTED_SAME, CURVE, POLYLINE, PARTIAL, OPEN2, TINY, RECT))

    def rand_call(depth):
        kind = R.randrange(22)
        if kind < 8:
            flags = R.choice((0, 0, 0, STROKE, STROKE, ALIASED, FULL_COVER, RECT_AA, TEXT, ZERO_AREA, STROKE | ALIASED))
            g = rand_gs()
            m = rand_matrix()
            # The original stops (a CHECK) when it is to dash a stroke
            # through a matrix without scale: a few of those will do.
            while g and not g.endswith("-") and m and (m[0] != m[0] or m[0] == 0) and R.random() < 0.9:
                m = rand_matrix()
            return [draw(rand_path(), m, g, fill=color(rand_alpha()), stroke=color(rand_alpha()), ftype=R.choice("wwen"), flags=flags)]
        if kind == 8:
            return [cliprect(R.randrange(-3, 10), R.randrange(-3, 8), R.randrange(4, 20), R.randrange(4, 16))]
        if kind == 9:
            return [clipfill(R.choice((TRI, STAR, BLOB, RECT_INT, RECT, QUAD)), rand_matrix(), R.choice("we"), R.choice((0, 0, ALIASED)))]
        if kind == 10:
            return [clipstroke(R.choice((POLYLINE, TRI, HLINE, BLOB)), rand_matrix(), gs(R.randrange(3), R.randrange(3), 10, R.choice((1, 3, 5))))]
        if kind == 11:
            return ["save"]
        if kind == 12:
            return ["restore %d" % R.randrange(2)]
        if kind == 13:
            return [fillrect(R.randrange(-3, 10), R.randrange(-3, 8), R.randrange(4, 20), R.randrange(4, 16), color(rand_alpha()))]
        if kind == 14:
            return ["setblend %s %d %d %d" % (src(R.choice(COLOR_SOURCES), R.randrange(1, 18), R.randrange(1, 14)), R.randrange(-5, 12), R.randrange(-5, 9), R.choice((0, 0, R.randrange(16))))]
        if kind == 15:
            return ["stretchblend %s %d %d %d %d %d %d" % (src(R.choice(SOURCES), R.randrange(1, 18), R.randrange(1, 14)), R.randrange(-5, 12), R.randrange(-5, 9), R.randrange(-14, 20), R.randrange(-10, 16), R.choice((0, 1, 2, 4, 8)), R.choice((0, 0, R.randrange(16))))]
        if kind == 16:
            return ["setmask %s %d %d %s" % (src(R.choice(MASK_SOURCES), R.randrange(1, 18), R.randrange(1, 14)), R.randrange(-5, 12), R.randrange(-5, 9), color(rand_alpha()))]
        if kind == 17:
            return ["stretchmask %s %d %d %d %d %s" % (src(R.choice(MASK_SOURCES), R.randrange(1, 18), R.randrange(1, 14)), R.randrange(-5, 12), R.randrange(-5, 9), R.randrange(-14, 20), R.randrange(-10, 16), color(rand_alpha()))]
        if kind == 18:
            return ["start %s %s %s %s %d %d" % (src(R.choice(SOURCES), R.randrange(1, 18), R.randrange(1, 14)), f(R.choice((1.0, 1.0, 0.5))), color(rand_alpha()), matrix(R.choice(IMAGE_MATRICES)[1]), R.choice((0, 1, 2, 4)), R.randrange(2))]
        if kind == 19:
            return ["knockout %d" % R.randrange(2)]
        if kind == 20:
            return ["baseclip %d %d %d %d" % (R.randrange(-3, 6), R.randrange(-3, 5), R.randrange(6, 20), R.randrange(5, 16))]
        if depth < 2:
            calls = ["scope"]
            for _ in range(R.randrange(1, 4)):
                calls += rand_call(depth + 1)
            return calls + ["endscope"]
        return ["getdibits %s %d %d" % (src(R.choice(("bgr", "bgrx", "bgra", "mask8")), R.randrange(1, 12), R.randrange(1, 10)), R.randrange(-4, 10), R.randrange(-4, 8))]

    for n in range(120):
        fmt, rbo = DEVS[n % 8]
        back = ("-", "-", "r", "self")[(n // 8) % 4]
        wrap = "-"
        if n % 10 == 9:
            wrap = str(R.choice((0, 2, 4, 6, 8, 16, 24)))
        elif n % 10 in (3, 6):
            wrap = str(R.choice((512, 768, 768 | 2, 768 | 8)))
        calls = []
        for _ in range(R.randrange(3, 9)):
            calls += rand_call(0)
        case("script-%d-%s%d-%s-w%s" % (n, fmt, rbo, back[0], wrap), dev(fmt, rbo, backdrop=back, wrap=wrap), calls)


def main():
    rects()
    lines()
    zero_area()
    fill_stroke()
    plain()
    clips()
    fillrects()
    getdibits()
    setdibits()
    stretches()
    masks()
    images()
    helpers()
    misc()
    random_scripts()
    head = "# Written by ref/gen_cases.py, which says what is in here.\n"
    head += "".join("path %s %s\n" % (name, spec) for spec, name in PATHS.items())
    with open(sys.argv[1], "w") as out:
        out.write(head + "\n".join(CASES) + "\n")
    sys.stderr.write("%d cases\n" % sum(1 for l in CASES if l == "end"))


if __name__ == "__main__":
    main()
