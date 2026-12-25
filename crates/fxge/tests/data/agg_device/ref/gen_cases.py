#!/usr/bin/env python3
"""Writes the cases of the AGG device reference.

usage: gen_cases.py cases.txt cases_transform.txt

A case is a device over a fresh bitmap and the calls made on it:

    case <name>
    dev <format> <width> <height> <rgb byte order> <init> <backdrop>
    <call>
    ...
    end

Before the cases the paths they draw are listed, "path <name> <points>"; a
call names its path, "@<name>".

ref/driver.cpp says what the calls are and how paths, matrices, graph states
and bitmaps are written (floats are the eight hex digits of their bits, so
that both sides read the same number). The cases are deterministic: the
generator below is seeded with a constant.

cases.txt has everything but the images that the device hands to
CFX_ImageTransformer (StartDIBits with a matrix that turns or shears the
image); those are in cases_transform.txt.

What is covered:

- fills: winding and even-odd, of polygons, curves, self-intersecting,
  tiny, huge (beyond the +-32000 the device clamps to), partly and wholly
  off-bitmap paths, paths that are not well formed (no move, a move alone,
  lines of no length, curves with too few points, coordinates that are not
  numbers), with alpha 0, 1, 128, 254, 255, with and without full_cover and
  aliased_path, through matrices;
- strokes: every cap with every join, miter limits, widths from 0 up, dash
  patterns (odd counts, lengths of zero, negative ones, cycles too short to
  be dashed, phases that are big or negative, lengths that are not numbers,
  more lengths than agg keeps), through matrices (scaled, turned, sheared,
  mirrored, degenerate), with zero_area;
- knockout groups: with a backdrop bitmap of its own and with the device as
  its own backdrop;
- every format the device takes (k8bppMask, k8bppRgb, kBgr, kBgrx, kBgra),
  the colour ones in both byte orders;
- clips: rectangles, filled paths, stroked paths, nested, saved and
  restored with and without keeping the saved state;
- FillRect, GetDIBits, SetDIBits, StretchDIBits and StartDIBits /
  ContinueDIBits with bitmaps and masks of every format, blend modes, the
  resample options, and clips;
- Clear, MultiplyAlpha, MultiplyAlphaMask and the capabilities.
"""

import math
import random
import struct
import sys

R = random.Random(20261225)

MAIN = []
TRANSFORM = []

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


def dev(fmt, rbo=0, init=None, backdrop="-", w=16, h=12):
    if init is None:
        init = "r" + seed()
    if backdrop == "r":
        backdrop = "r" + seed()
    return "dev %s %d %d %d %s %s" % (fmt, w, h, rbo, init, backdrop)


def case(name, dev_line, calls, out=None):
    out = MAIN if out is None else out
    out.append("case %s" % name)
    out.append(dev_line)
    out.extend(calls)
    out.append("end")


def draw(p, m=None, g=None, fill="00000000", stroke="00000000", knockout=0, ftype="w", flags=0):
    return "draw %s %s %s %s %s %d %s %d" % (
        path(p),
        matrix(m),
        g if g else "-",
        fill,
        stroke,
        knockout,
        ftype,
        flags,
    )


def clipfill(p, m=None, ftype="w", flags=0):
    return "clipfill %s %s %s %d" % (path(p), matrix(m), ftype, flags)


def clipstroke(p, m, g):
    return "clipstroke %s %s %s" % (path(p), matrix(m), g)


def fillrect(l, t, r, b, c):
    return "fillrect %d %d %d %d %s" % (l, t, r, b, c)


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
NESTED_OPPOSITE = [
    ("m", 1, 1), ("l", 15, 1), ("l", 15, 11), ("L", 1, 11),
    ("m", 5, 4), ("l", 5, 8), ("l", 11, 8), ("L", 11, 4),
]
BLOB = [
    ("m", 2, 6), ("b", 2, 0), ("b", 14, 0), ("b", 14, 6),
    ("b", 14, 12), ("b", 2, 12), ("B", 2, 6),
]
CURVE = [("m", 1, 10), ("b", 4, -4), ("b", 10, 16), ("b", 15, 2)]
LOOP = [("m", 2, 10), ("b", 20, 0), ("b", -4, 0), ("b", 14, 10)]
TINY = [("m", 5.2, 5.2), ("l", 5.6, 5.3), ("L", 5.4, 5.7)]
HUGE = [("m", -100000, -100000), ("l", 100000, -50000), ("L", 0, 100000)]
EDGE = [("m", -32000, 3), ("l", 32000, 5), ("l", 32000, 8), ("L", -32000, 7)]
OFF = [("m", 30, 30), ("l", 40, 30), ("L", 35, 40)]
PARTIAL = [("m", -5, -3), ("l", 10, 5), ("L", -2, 14)]
OPEN2 = [("m", 1, 1), ("l", 7, 2), ("l", 3, 6), ("m", 9, 5), ("l", 15, 6), ("l", 11, 11)]
ZEROLINE = [("m", 5, 5), ("l", 5, 5)]
ZEROLINE2 = [("m", 5, 5), ("l", 5, 5), ("m", 9, 3), ("l", 9, 3), ("m", 2, 8), ("l", 2, 8), ("l", 4, 9)]
ZEROLINE_CLOSED = [("m", 5, 5), ("L", 5, 5)]
SINGLE_MOVE = [("m", 4, 4)]
MOVES = [("m", 4, 4), ("m", 6, 6), ("M", 8, 3)]
LINE_ONLY = [("l", 2, 2), ("l", 10, 8), ("l", 3, 10)]
BEZ_SHORT = [("m", 2, 2), ("b", 5, 9), ("b", 9, 2)]
BEZ_FIRST = [("b", 1, 1), ("b", 5, 9), ("b", 9, 1), ("b", 13, 9), ("l", 13, 2)]
BEZ_CLOSE = [("m", 2, 2), ("B", 5, 9), ("b", 9, 2), ("b", 13, 9), ("l", 2, 9)]
NANPATH = [("m", NAN, 3), ("l", 10, INF), ("L", -INF, 8)]
NANPATH2 = [("m", 2, 2), ("l", NAN, NAN), ("l", 12, 3), ("L", 7, 10)]
POLYLINE = [("m", 2, 9), ("l", 6, 2), ("l", 8, 9), ("l", 13, 3)]
CLOSED_TRI = [("m", 3, 3), ("l", 13, 4), ("L", 7, 10)]
HLINE = [("m", 2, 6), ("l", 14, 6)]
VLINE = [("m", 8.5, 1), ("l", 8.5, 11)]
DIAG = [("m", 1, 1), ("l", 15, 11)]
RETURN = [("m", 3, 6), ("l", 12, 6), ("l", 3, 6)]
HAIR = [("m", 2, 2.5), ("l", 13, 2.5), ("l", 13, 9.5), ("L", 2, 9.5)]
LONG = [("m", -50000, 6), ("l", 50000, 6.5)]

FILL_PATHS = [
    ("tri", TRI), ("quad", QUAD), ("rect", RECT), ("rectint", RECT_INT), ("star", STAR),
    ("nestsame", NESTED_SAME), ("nestopp", NESTED_OPPOSITE), ("blob", BLOB),
    ("curve", CURVE), ("loop", LOOP), ("tiny", TINY), ("huge", HUGE), ("edge", EDGE),
    ("off", OFF), ("partial", PARTIAL), ("open2", OPEN2), ("zeroline", ZEROLINE),
    ("zeroline2", ZEROLINE2), ("zeroclosed", ZEROLINE_CLOSED), ("move", SINGLE_MOVE),
    ("moves", MOVES), ("bezshort", BEZ_SHORT),
    ("bezfirst", BEZ_FIRST), ("bezclose", BEZ_CLOSE), ("nan", NANPATH), ("nan2", NANPATH2),
    ("empty", []),
]
# A path that begins with a line (LINE_ONLY) is not filled here: agg's
# rasterizer then clips the line against the point before it, which it has
# not been given, and whose members (m_prev_x, m_prev_y, m_prev_flags) the
# original does not initialize. What it draws depends on what was in memory;
# the port has zeros there. (PDFium's content parser drops a line that no
# move precedes, so pages do not have such paths.) Stroked, the path is well
# defined, and it is among the paths below.
STROKE_PATHS = [
    ("poly", POLYLINE), ("closedtri", CLOSED_TRI), ("hline", HLINE), ("vline", VLINE),
    ("diag", DIAG), ("return", RETURN), ("hair", HAIR), ("curve", CURVE), ("blob", BLOB),
    ("loop", LOOP), ("star", STAR), ("open2", OPEN2),
]
DEGENERATE_PATHS = [
    ("zeroline", ZEROLINE), ("zeroline2", ZEROLINE2), ("zeroclosed", ZEROLINE_CLOSED),
    ("move", SINGLE_MOVE), ("moves", MOVES), ("lineonly", LINE_ONLY),
    ("bezshort", BEZ_SHORT), ("bezfirst", BEZ_FIRST), ("bezclose", BEZ_CLOSE),
    ("tiny", TINY), ("huge", HUGE), ("long", LONG), ("off", OFF), ("empty", []),
    ("nan2", NANPATH2),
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
    ("rot30", rot(30)),
    ("rot90", rot(90)),
    ("rot200s", rot(200, s=1.3)),
    ("shear", (1, 0.3, 0.6, 1, -3, -1)),
    ("flipy", (1, 0, 0, -1, 0, 12)),
    ("flipx", (-1, 0, 0, 1, 16, 0)),
    ("nonuni", (1.5, 0, 0, 0.6, -2, 2)),
    ("tall", (0.2, 0, 0, 3, 6, -12)),
    ("swap", (0, 1, 1, 0, 2, -2)),
    ("big", (100, 0, 0, 100, -800, -600)),
    ("small", (0.01, 0, 0, 0.01, 8, 6)),
    ("frac", (1, 0, 0, 1, 0.37, 0.61)),
    ("singular", (1, 2, 0.5, 1, 0, 0)),
]
# Matrices with which the scale of a stroke is zero or not a number.
BAD_MATRICES = [
    ("zero", (0, 0, 0, 0, 5, 5)),
    ("zeroab", (0, 0, 1, 1, 3, 3)),
    ("nanm", (NAN, 0, 0, 1, 0, 0)),
    ("infm", (INF, 0, 0, 1, 0, 0)),
]

DASHES = [
    ("d32", (3, 2), 0),
    ("d1", (1,), 0),
    ("d213", (2, 1, 3), 0),
    ("d0_2", (0, 2), 0),
    ("d2_0", (2, 0), 0),
    ("d00", (0, 0), 0),
    ("dtiny", (0.00001, 0.00001), 0),
    ("dshort", (0.04, 0.04), 0),
    ("dlimit", (0.05, 0.05), 0),
    ("dneg", (-1, 2), 0),
    ("dnegall", (-1, -2), 0),
    ("dphase", (3, 2), 1.5),
    ("dbigphase", (3, 2), 1000.5),
    ("dnegphase", (3, 2), -1.25),
    ("dbignegphase", (2, 1, 3), -777.75),
    ("dnan", (3, NAN), 0),
    ("dinf", (INF, 2), 0),
    ("dmany", tuple(0.5 + (k % 3) * 0.25 for k in range(40)), 0.3),
    ("dfrac", (0.3, 0.7, 1.1, 0.2), 0.1),
    ("dlong", (100, 100), 95),
    ("dsmallish", (0.000001, 0.5), 0),
    ("dnanphase", (3, 2), NAN),
]


def fills():
    n = 0
    # Every path in every format.
    both = ("tri", "star", "nestsame", "nestopp", "blob", "loop", "open2", "bezfirst")
    for fmt, rbo in DEVS:
        for name, p in FILL_PATHS:
            for ftype in "we":
                if name not in both and ftype != "we"[(len(name) + rbo) % 2]:
                    continue
                alpha = ALPHAS[n % 5] if n % 3 else 255
                n += 1
                case(
                    "fill-%s%d-%s-%s" % (fmt, rbo, name, ftype),
                    dev(fmt, rbo),
                    [draw(p, None, None, fill=color(alpha), ftype=ftype)],
                )
    # Alpha, full_cover and aliased_path.
    for fmt, rbo in DEVS:
        for alpha in ALPHAS:
            for flags in (0, 1, 2, 3):
                p = (TRI, STAR, BLOB, QUAD)[(alpha + flags) % 4]
                case(
                    "fillalpha-%s%d-%d-%d" % (fmt, rbo, alpha, flags),
                    dev(fmt, rbo),
                    [draw(p, None, None, fill=color(alpha), ftype="w", flags=flags)],
                )
    # Onto a cleared bitmap (alpha 0 in a kBgra device).
    for fmt, rbo in DEVS:
        for alpha in (128, 255):
            for flags in (0, 2):
                case(
                    "fillclear-%s%d-%d-%d" % (fmt, rbo, alpha, flags),
                    dev(fmt, rbo, init="c00000000"),
                    [
                        draw(STAR, None, None, fill=color(alpha), ftype="e", flags=flags),
                        draw(TRI, None, None, fill=color(alpha), ftype="w", flags=flags),
                    ],
                )
    # Matrices.
    k = 0
    for mname, m in MATRICES + BAD_MATRICES:
        for name, p in (("tri", TRI), ("blob", BLOB), ("star", STAR), ("rect", RECT)):
            fmt, rbo = DEVS[2 + k % 6]
            k += 1
            case(
                "fillmatrix-%s-%s-%s%d" % (mname, name, fmt, rbo),
                dev(fmt, rbo),
                [draw(p, m, None, fill=color(ALPHAS[1 + k % 4]), ftype="we"[k % 2])],
            )
    # A device with the red byte first that has 8 bits per pixel: the
    # original does not mean it to be, and draws all the same.
    for fmt in ("mask8", "rgb8"):
        case(
            "fill-%s-rbo" % fmt,
            dev(fmt, 1),
            [draw(TRI, None, None, fill=color(200), ftype="w")],
        )


def strokes():
    k = 0
    # Every cap with every join, at every width.
    for cap in range(3):
        for join in range(3):
            for width in (0, 0.05, 0.5, 1, 2.5, 6):
                for name, p in (("poly", POLYLINE), ("closedtri", CLOSED_TRI)):
                    fmt, rbo = DEVS[k % 8]
                    k += 1
                    case(
                        "stroke-c%dj%d-w%s-%s-%s%d" % (cap, join, width, name, fmt, rbo),
                        dev(fmt, rbo),
                        [draw(p, None, gs(cap, join, 10, width), stroke=color(ALPHAS[1 + k % 4]), ftype="n")],
                    )
    # Miter limits.
    for miter in (0, 0.5, 1, 1.5, 4, 10, 100):
        for width in (1, 3):
            for name, p in (("poly", POLYLINE), ("star", STAR)):
                fmt, rbo = DEVS[k % 8]
                k += 1
                case(
                    "stroke-miter%s-w%d-%s-%s%d" % (miter, width, name, fmt, rbo),
                    dev(fmt, rbo),
                    [draw(p, None, gs(0, 0, miter, width), stroke=color(255), ftype="n")],
                )
    # The other paths.
    for name, p in STROKE_PATHS:
        for cap, join, width in ((0, 0, 1), (1, 1, 2), (2, 2, 3.5)):
            fmt, rbo = DEVS[k % 8]
            k += 1
            case(
                "stroke-%s-c%dj%d-%s%d" % (name, cap, join, fmt, rbo),
                dev(fmt, rbo),
                [draw(p, None, gs(cap, join, 10, width), stroke=color(ALPHAS[1 + k % 4]), ftype="n")],
            )
    # Paths that are not well formed.
    for name, p in DEGENERATE_PATHS:
        for cap in range(3):
            fmt, rbo = DEVS[k % 8]
            k += 1
            case(
                "strokedeg-%s-c%d-%s%d" % (name, cap, fmt, rbo),
                dev(fmt, rbo),
                [
                    draw(p, None, gs(cap, cap, 10, 2), stroke=color(255), ftype="n"),
                    draw(p, None, gs(cap, cap, 10, 1, 0, (2, 1)), stroke=color(128), ftype="n"),
                ],
            )
    # Dashes.
    for dname, dashes, phase in DASHES:
        for cap in range(3):
            for name, p in (("poly", POLYLINE), ("hair", HAIR)):
                fmt, rbo = DEVS[k % 8]
                k += 1
                case(
                    "dash-%s-c%d-%s-%s%d" % (dname, cap, name, fmt, rbo),
                    dev(fmt, rbo),
                    [draw(p, None, gs(cap, k % 3, 10, (1, 2, 0.5)[k % 3], phase, dashes), stroke=color(ALPHAS[1 + k % 4]), ftype="n")],
                )
    # Dashes whose cycle is around a tenth of a pixel once scaled.
    for dname, dashes, m in (
        ("up", (0.02, 0.02), (4, 0, 0, 4, -24, -18)),
        ("down", (3, 2), (0.01, 0, 0, 0.01, 8, 6)),
        ("downlimit", (5, 5), (0.01, 0, 0, 0.01, 8, 6)),
        ("downover", (6, 5), (0.01, 0, 0, 0.01, 8, 6)),
    ):
        for name, p in (("poly", POLYLINE), ("long", LONG)):
            fmt, rbo = DEVS[k % 8]
            k += 1
            case(
                "dashscale-%s-%s-%s%d" % (dname, name, fmt, rbo),
                dev(fmt, rbo),
                [draw(p, m, gs(0, 0, 10, 1, 0, dashes), stroke=color(255), ftype="n")],
            )
    # Matrices, with and without dashes and zero_area.
    for mname, m in MATRICES:
        for name, p in (("poly", POLYLINE), ("blob", BLOB)):
            for dashes in ((), (2, 1.5)):
                for flags in (0, 4, 8):
                    if flags == 8 and dashes:
                        continue
                    fmt, rbo = DEVS[k % 8]
                    k += 1
                    case(
                        "strokematrix-%s-%s-d%d-f%d-%s%d" % (mname, name, len(dashes), flags, fmt, rbo),
                        dev(fmt, rbo),
                        [draw(p, m, gs(k % 3, k % 3, 10, (0, 1, 2.5)[k % 3], 0.5, dashes), stroke=color(ALPHAS[1 + k % 4]), ftype="n", flags=flags)],
                    )
    for mname, m in BAD_MATRICES:
        for dashes in ((), (2, 1.5)):
            for flags in (0, 4):
                fmt, rbo = DEVS[k % 8]
                k += 1
                case(
                    "strokebadmatrix-%s-d%d-f%d-%s%d" % (mname, len(dashes), flags, fmt, rbo),
                    dev(fmt, rbo),
                    [draw(POLYLINE, m, gs(0, 0, 10, 1, 0, dashes), stroke=color(255), ftype="n", flags=flags)],
                )
    # Widths and miter limits that are not numbers.
    for wname, width, miter in (("nanw", NAN, 10), ("infw", INF, 10), ("negw", -3, 10), ("nanmiter", 2, NAN), ("negmiter", 2, -1)):
        for join in range(3):
            fmt, rbo = DEVS[k % 8]
            k += 1
            case(
                "strokeodd-%s-j%d-%s%d" % (wname, join, fmt, rbo),
                dev(fmt, rbo),
                [draw(POLYLINE, None, gs(join, join, miter, width), stroke=color(255), ftype="n")],
            )
    # Fill and stroke in one call; alpha, full_cover and aliased_path.
    for fmt, rbo in DEVS:
        for alpha in ALPHAS:
            for flags in (0, 1, 2):
                case(
                    "fillstroke-%s%d-%d-%d" % (fmt, rbo, alpha, flags),
                    dev(fmt, rbo),
                    [draw(QUAD, None, gs(1, 1, 10, 2), fill=color(255 - alpha), stroke=color(alpha), ftype="e", flags=flags)],
                )


def knockout():
    k = 0
    for fmt, rbo in DEVS + [("mask8", 1), ("rgb8", 1)]:
        for back in ("-", "r", "self", "c00000000"):
            if rbo and fmt in ("mask8", "rgb8") and back != "r":
                continue
            for full_cover in (0, 2):
                for alpha in (128, 255):
                    for clip in (0, 1):
                        if clip and (k % 3):
                            k += 1
                            continue
                        k += 1
                        calls = []
                        if clip:
                            calls.append(clipfill(BLOB))
                        calls.append(
                            draw(TRI, None, gs(1, 1, 10, 3), fill=color(200), stroke=color(alpha), knockout=1, ftype="w", flags=full_cover)
                        )
                        calls.append(
                            draw(POLYLINE, None, gs(0, 0, 10, 2, 0, (2, 1)), stroke=color(alpha), knockout=1, ftype="n", flags=full_cover)
                        )
                        case(
                            "knockout-%s%d-%s-f%d-a%d-c%d" % (fmt, rbo, back[0], full_cover, alpha, clip),
                            dev(fmt, rbo, init=("c00000000" if k % 4 == 0 else None), backdrop=back),
                            calls,
                        )
    # Alpha that becomes zero under a clip, over a backdrop without alpha.
    # With the red byte first the original then divides by an alpha of zero
    # (CompositeSpan, the device being kBgra): undefined in C++, what the
    # sanitizer build stops at in six of the knockout cases, and zero on the
    # ARM processor that the expected data come from. The port gives zero.
    for rbo in (0, 1):
        for full_cover in (0, 2):
            case(
                "knockout-zero-%d-%d" % (rbo, full_cover),
                dev("bgra", rbo, init="c00000000", backdrop="c00000000"),
                [
                    clipfill(STAR, None, "e"),
                    draw(QUAD, None, gs(0, 0, 10, 4), stroke=color(1), knockout=1, ftype="n", flags=full_cover),
                    draw(TRI, None, gs(0, 0, 10, 4), stroke=color(255), knockout=1, ftype="n", flags=full_cover),
                ],
            )


def clips():
    k = 0
    paint = lambda: [
        "clipbox",
        fillrect(0, 0, 16, 12, color(ALPHAS[1 + k % 4])),
        draw(QUAD, None, gs(1, 1, 10, 2), fill=color(180), stroke=color(255), ftype="w"),
    ]
    # Rectangles: the clip stays a box.
    rects = [
        ("in", [("m", 3, 9), ("l", 3, 2), ("l", 12, 2), ("L", 12, 9)], None),
        ("frac", RECT, None),
        ("out", [("m", 20, 30), ("l", 20, 20), ("l", 30, 20), ("L", 30, 30)], None),
        ("part", [("m", -4, 6), ("l", -4, -3), ("l", 9, -3), ("L", 9, 6)], None),
        ("scaled", RECT, (0.5, 0, 0, 0.5, 4, 3)),
        ("flipped", RECT, (1, 0, 0, -1, 0, 12)),
        ("turned", RECT, (0, 1, -1, 0, 14, -1)),
        ("rotated", RECT, rot(30)),
        ("open", [("m", 3, 9), ("l", 3, 2), ("l", 12, 2), ("l", 12, 9)], None),
        ("five", [("m", 3, 9), ("l", 3, 2), ("l", 12, 2), ("l", 12, 9), ("l", 3, 9)], None),
        ("thin", [("m", 3, 5), ("l", 3, 5), ("l", 12, 5), ("L", 12, 5)], None),
        ("nan", [("m", NAN, 9), ("l", NAN, 2), ("l", 12, 2), ("L", 12, 9)], None),
    ]
    for rname, p, m in rects:
        for fmt, rbo in (DEVS[k % 8], DEVS[(k + 3) % 8]):
            k += 1
            case("cliprect-%s-%s%d" % (rname, fmt, rbo), dev(fmt, rbo), [clipfill(p, m)] + paint())
    # Paths: the clip gets a mask.
    for name, p in FILL_PATHS:
        for ftype in "we":
            for flags in (0, 1):
                if flags and name not in ("tri", "star", "blob"):
                    continue
                fmt, rbo = DEVS[k % 8]
                k += 1
                case(
                    "clippath-%s-%s-f%d-%s%d" % (name, ftype, flags, fmt, rbo),
                    dev(fmt, rbo),
                    [clipfill(p, None, ftype, flags)] + paint(),
                )
    for mname, m in MATRICES[1:]:
        fmt, rbo = DEVS[k % 8]
        k += 1
        case("clippath-matrix-%s-%s%d" % (mname, fmt, rbo), dev(fmt, rbo), [clipfill(STAR, m, "e")] + paint())
    # A clip without a fill type. The original has a DCHECK against it; built
    # for release, as here, it fills by the winding rule.
    for name, p in (("star", STAR), ("rect", RECT_INT)):
        case("clippath-nofill-%s" % name, dev("bgra", 0), [clipfill(p, None, "n")] + paint())
    # Strokes.
    for name, p in STROKE_PATHS[:6] + DEGENERATE_PATHS[:6]:
        for g, m in (
            (gs(0, 0, 10, 2), None),
            (gs(1, 1, 10, 3, 0.5, (2, 1)), None),
            (gs(2, 2, 10, 1.5), (1.2, 0.2, -0.3, 0.9, 1, 1)),
        ):
            fmt, rbo = DEVS[k % 8]
            k += 1
            case("clipstroke-%s-%d-%s%d" % (name, k, fmt, rbo), dev(fmt, rbo), [clipstroke(p, m, g)] + paint())
    # Nested clips, saved and restored.
    shapes = [
        ("rect", clipfill(RECT_INT)),
        ("rect2", clipfill([("m", 6, 11), ("l", 6, 1), ("l", 15, 1), ("L", 15, 11)])),
        ("tri", clipfill(TRI)),
        ("star", clipfill(STAR, None, "e")),
        ("stroke", clipstroke(POLYLINE, None, gs(1, 1, 10, 4))),
        ("off", clipfill(OFF)),
    ]
    for aname, a in shapes:
        for bname, b in shapes:
            for keep in (0, 1):
                fmt, rbo = DEVS[k % 8]
                k += 1
                if (aname == "off" or bname == "off") and keep:
                    continue
                case(
                    "clipnest-%s-%s-k%d-%s%d" % (aname, bname, keep, fmt, rbo),
                    dev(fmt, rbo),
                    [a, "clipbox", "save", b]
                    + paint()
                    + ["restore %d" % keep]
                    + paint()
                    + ["restore 0"]
                    + paint()
                    + ["restore 1", "clipbox", fillrect(1, 1, 15, 11, color(128))],
                )
    # Saving without a clip, restoring more often than saving.
    for fmt, rbo in DEVS:
        case(
            "clipstack-%s%d" % (fmt, rbo),
            dev(fmt, rbo),
            ["restore 0", "clipbox", "save", "save", clipfill(TRI), "save", clipfill(RECT_INT)]
            + paint()
            + ["restore 1"]
            + paint()
            + ["restore 0", "restore 0"]
            + paint()
            + ["restore 0", "restore 1", "clipbox", fillrect(2, 2, 14, 10, color(90))],
        )


def fillrects():
    rects = [(2, 2, 9, 7), (-3, -2, 5, 4), (10, 8, 30, 30), (5, 5, 5, 9), (12, 9, 4, 3), (-100000, -100000, 100000, 100000), (20, 20, 30, 30)]
    for fmt, rbo in DEVS + [("mask8", 1), ("rgb8", 1)]:
        for alpha in ALPHAS:
            for clip in ("none", "rect", "mask"):
                for init in ("r", "c"):
                    if init == "c" and (alpha in (0, 254) or clip == "rect" or fmt != "bgra"):
                        continue
                    calls = []
                    if clip == "rect":
                        calls.append(clipfill(RECT_INT))
                    elif clip == "mask":
                        calls.append(clipfill(BLOB))
                    for l, t, r, b in rects:
                        calls.append(fillrect(l, t, r, b, color(alpha)))
                    case(
                        "fillrect-%s%d-a%d-%s-%s" % (fmt, rbo, alpha, clip, init),
                        dev(fmt, rbo, init=("c00000000" if init == "c" else None)),
                        calls,
                    )


def getdibits():
    k = 0
    spots = [(0, 0), (3, 2), (-2, -3), (9, 7), (30, 30), (-40, 0)]
    for fmt, rbo in DEVS:
        for back in ("-", "r", "self"):
            for kind in ("bgr", "bgrx", "bgra", "mask8", "rgb8", "rgb8p", "mask1", "rgb1"):
                for n in range(2):
                    # The original stops in a CHECK for most destinations of
                    # one bit per pixel: a few of those will do.
                    if kind in ("mask1", "rgb1") and (n or fmt != "bgr"):
                        continue
                    if n and back == "-" and kind in ("rgb8", "rgb8p"):
                        continue
                    left, top = spots[k % 6]
                    w, h = ((8, 6), (12, 8), (5, 14))[k % 3]
                    k += 1
                    case(
                        "getdibits-%s%d-%s-%s-%d" % (fmt, rbo, back[0], kind, n),
                        dev(fmt, rbo, backdrop=back, w=12, h=8),
                        [draw(TRI, None, None, fill=color(200), ftype="w"), "getdibits %s %d %d" % (src(kind, w, h), left, top)],
                    )


def clip_calls(clip):
    if clip == "rect":
        return [clipfill(RECT_INT)]
    if clip == "mask":
        return [clipfill(BLOB)]
    if clip == "empty":
        return [clipfill(OFF)]
    return []


def setdibits():
    k = 0
    clipkinds = ("none", "rect", "mask", "none", "mask", "empty")
    for fmt, rbo in DEVS:
        for kind in SOURCES:
            blends = [0, 1 + k % 11, 12 + k % 4]
            for blend in blends:
                clip = clipkinds[k % 6]
                w, h = ((10, 8), (16, 12), (7, 15))[k % 3]
                l, t, r, b = ((0, 0, w, h), (1, 2, w - 1, h - 1), (-2, -1, w + 3, h + 2), (3, 1, 4, 2))[k % 4]
                left, top = ((0, 0), (3, 2), (-4, -3), (11, 9))[(k // 2) % 4]
                k += 1
                case(
                    "setdibits-%s%d-%s-b%d-%s" % (fmt, rbo, kind, blend, clip),
                    dev(fmt, rbo, init=("c00000000" if k % 5 == 0 else None)),
                    clip_calls(clip)
                    + ["setdibits %s %s %d %d %d %d %d %d %d" % (src(kind, w, h), color(ALPHAS[k % 5]), l, t, r, b, left, top, blend)],
                )
    # Every blend mode, with colour sources.
    for blend in range(16):
        for fmt, rbo in (("bgr", 0), ("bgrx", 0), ("bgra", 0), ("bgra", 1), ("rgb8", 0), ("mask8", 0)):
            kind = ("bgr", "bgrx", "bgra", "rgb8p")[(blend + rbo) % 4]
            case(
                "setblend-%s%d-%s-b%d" % (fmt, rbo, kind, blend),
                dev(fmt, rbo),
                ["setdibits %s 00000000 0 0 16 12 0 0 %d" % (src(kind, 16, 12), blend)],
            )


def stretches():
    k = 0
    clipkinds = ("none", "rect", "mask", "none")
    for fmt, rbo in DEVS:
        for kind in SOURCES:
            for n in range(3):
                clip = clipkinds[k % 4]
                sw, sh = ((5, 4), (30, 20), (16, 3), (9, 9))[k % 4]
                left, top, dw, dh = (
                    (0, 0, 16, 12),
                    (2, 1, 11, 9),
                    (14, 10, -12, -8),
                    (-5, -4, 30, 25),
                    (1, 11, 13, -10),
                    (15, 1, -14, 9),
                    (3, 3, 4, 3),
                    (0, 0, sw, sh),
                )[k % 8]
                cl, ct, cr, cb = ((0, 0, 16, 12), (2, 2, 13, 10), (-10, -10, 40, 40), (5, 4, 6, 5), (20, 20, 30, 30))[(k // 3) % 5]
                opts = (0, 1, 2, 4, 8, 3)[k % 6]
                blend = 0 if k % 4 else (1 + k % 15)
                k += 1
                case(
                    "stretch-%s%d-%s-%d-%s" % (fmt, rbo, kind, n, clip),
                    dev(fmt, rbo, init=("c00000000" if k % 5 == 0 else None)),
                    clip_calls(clip)
                    + ["stretch %s %s %d %d %d %d %d %d %d %d %d %d" % (src(kind, sw, sh), color(ALPHAS[1 + k % 4]), left, top, dw, dh, cl, ct, cr, cb, opts, blend)],
                )


def image_matrix(kind):
    """Matrices that take the unit square to the device: the image is only
    scaled and mirrored, so that the device stretches it."""
    return {
        "full": (16, 0, 0, -12, 0, 12),
        "part": (11, 0, 0, -9, 2, 10.5),
        "up": (9, 0, 0, 7, 3, 2),
        "flipx": (-12, 0, 0, -8, 14, 10),
        "frac": (10.4, 0, 0, -7.3, 2.3, 9.6),
        "over": (30, 0, 0, -25, -5, 20),
        "slight": (12, 0.3, 0.4, -9, 2, 10),
        "tinyw": (0.4, 0, 0, -9, 5, 10),
        "empty": (0.2, 0, 0, -0.3, 5.3, 5.6),
        "off": (10, 0, 0, -8, 40, 60),
        "same": (16, 0, 0, -12, 0, 12),
    }[kind]


def vertical_matrix(kind):
    """Matrices that turn the image by a quarter: the device stretches it
    into columns."""
    return {
        "bc": (0, 9, 11, 0, 2, 1),
        "b-c": (0, 9, -11, 0, 14, 1),
        "-bc": (0, -9, 11, 0, 2, 11),
        "-b-c": (0, -9, -11, 0, 14, 11),
        "skew": (0.2, 9, -11, 0.1, 13.5, 1.2),
        "over": (0, 30, -25, 0, 20, -8),
    }[kind]


def transform_matrix(kind):
    """Matrices that turn or shear the image: the device transforms it."""
    r = math.radians(30)
    c, s = math.cos(r), math.sin(r)
    return {
        "rot30": (10 * c, 10 * s, 8 * s, -8 * c, 3, 6),
        "rot30up": (10 * c, 10 * s, -8 * s, 8 * c, 6, 1),
        "shearx": (10, 0, 4, -8, 1, 10),
        "sheary": (10, 3, 0, -8, 2, 9),
        "rot45": (7, 7, 6, -6, 1, 5),
        "rot90big": (3, 9, -11, 2, 13, 1),
        "rot135": (-7, 7, 6, 6, 8, -1),
        "zeroa": (0, 5, 3, -8, 4, 9),
        "zerod": (10, 3, 0.2, 0, 2, 5),
        "over": (20, 14, 12, -22, -6, 14),
        "tiny": (0.6, 0.8, 0.7, -0.5, 6, 6),
        "singular": (8, 4, 4, 2, 2, 2),
    }[kind]


def images():
    k = 0
    clipkinds = ("none", "rect", "mask", "none")
    alphas = (1.0, 0.5, 1.0, 0.0, 0.999, 1.0)
    for fmt, rbo in DEVS:
        for kind in SOURCES:
            for mname in ("full", "part", "up", "flipx", "frac", "over", "slight", "tinyw", "empty", "off", "same"):
                if (k + len(mname)) % 3 and mname not in ("full", "part"):
                    k += 1
                    continue
                clip = clipkinds[k % 4]
                sw, sh = ((5, 4), (30, 20), (16, 3), (9, 9))[k % 4]
                if mname == "same":
                    sw, sh = 16, 12
                opts = (0, 1, 2, 4, 8, 3)[k % 6]
                alpha = alphas[k % 6]
                k += 1
                case(
                    "image-%s%d-%s-%s-%s" % (fmt, rbo, kind, mname, clip),
                    dev(fmt, rbo, init=("c00000000" if k % 5 == 0 else None)),
                    clip_calls(clip)
                    + ["start %s %s %s %s %d %d %d" % (src(kind, sw, sh), f(alpha), color(ALPHAS[1 + k % 4]), matrix(image_matrix(mname)), opts, k % 16 if k % 7 == 0 else 0, k % 2)],
                )
            for mname in ("bc", "b-c", "-bc", "-b-c", "skew", "over"):
                if (k + len(mname)) % 3 and mname not in ("bc", "-b-c"):
                    k += 1
                    continue
                clip = clipkinds[k % 4]
                sw, sh = ((5, 4), (30, 20), (16, 3), (9, 9))[k % 4]
                opts = (0, 1, 2, 4, 8, 3)[k % 6]
                alpha = alphas[k % 6]
                k += 1
                case(
                    "imagev-%s%d-%s-%s-%s" % (fmt, rbo, kind, mname, clip),
                    dev(fmt, rbo, init=("c00000000" if k % 5 == 0 else None)),
                    clip_calls(clip)
                    + ["start %s %s %s %s %d 0 %d" % (src(kind, sw, sh), f(alpha), color(ALPHAS[1 + k % 4]), matrix(vertical_matrix(mname)), opts, k % 2)],
                )
            for mname in ("rot30", "rot30up", "shearx", "sheary", "rot45", "rot90big", "rot135", "zeroa", "zerod", "over", "tiny", "singular"):
                if (k + len(mname)) % 4 and mname != "rot30":
                    k += 1
                    continue
                clip = clipkinds[k % 4]
                sw, sh = ((5, 4), (30, 20), (16, 3), (9, 9))[k % 4]
                opts = (0, 1, 2, 4, 8, 3)[k % 6]
                alpha = alphas[k % 6]
                k += 1
                case(
                    "imaget-%s%d-%s-%s-%s" % (fmt, rbo, kind, mname, clip),
                    dev(fmt, rbo, init=("c00000000" if k % 5 == 0 else None)),
                    clip_calls(clip)
                    + ["start %s %s %s %s %d 0 %d" % (src(kind, sw, sh), f(alpha), color(ALPHAS[1 + k % 4]), matrix(transform_matrix(mname)), opts, k % 2)],
                    out=TRANSFORM,
                )
    # A source of more than a million pixels is stretched in steps.
    for pause in (0, 1):
        for mname, m in (("h", image_matrix("part")), ("v", vertical_matrix("b-c"))):
            case(
                "imagebig-%s-p%d" % (mname, pause),
                dev("bgra", 0),
                ["start %s %s %s %s 0 0 %d" % (src("mask8", 1250, 801), f(0.75), color(255), matrix(m), pause)],
            )
        case(
            "imagebig-t-p%d" % pause,
            dev("bgra", 0),
            ["start %s %s %s %s 0 0 %d" % (src("mask8", 1250, 801), f(0.75), color(255), matrix(transform_matrix("rot30")), pause)],
            out=TRANSFORM,
        )
    # Two images started before either is continued cannot be said in a
    # case; an image after the clip has changed can.
    for fmt, rbo in DEVS:
        case(
            "imageclips-%s%d" % (fmt, rbo),
            dev(fmt, rbo),
            [
                clipfill(BLOB),
                "save",
                clipfill(RECT_INT),
                "start %s %s %s %s 0 0 0" % (src("bgra", 9, 9), f(1.0), color(255), matrix(image_matrix("full"))),
                "restore 0",
                "start %s %s %s %s 0 0 0" % (src("mask8", 9, 9), f(0.5), color(200), matrix(vertical_matrix("bc"))),
                "clipbox",
            ],
        )


def misc():
    for fmt, rbo in DEVS:
        for back in ("-", "r", "self"):
            case("caps-%s%d-%s" % (fmt, rbo, back[0]), dev(fmt, rbo, backdrop=back, w=5, h=3), ["caps"])
        for n, alpha in enumerate((0.0, 0.5, 1.0, 0.25, 2.0, -1.0)):
            case("mulalpha-%s%d-%d" % (fmt, rbo, n), dev(fmt, rbo), ["mulalpha %s" % f(alpha)])
        for kind, w, h in (("mask8", 16, 12), ("mask8", 8, 6), ("bgra", 16, 12), ("mask1", 16, 12)):
            case("mulmask-%s%d-%s-%d" % (fmt, rbo, kind, w), dev(fmt, rbo), ["mulmask %s" % src(kind, w, h)])
        for alpha in (0, 128, 255):
            case("clear-%s%d-%d" % (fmt, rbo, alpha), dev(fmt, rbo), ["clear %s" % color(alpha), draw(TRI, None, None, fill=color(128), ftype="w")])
    # Devices without pixels and of one pixel.
    for fmt, rbo in DEVS:
        for w, h in ((1, 1), (1, 9), (9, 1)):
            case(
                "small-%s%d-%dx%d" % (fmt, rbo, w, h),
                dev(fmt, rbo, w=w, h=h),
                [
                    draw(TRI, None, gs(1, 1, 10, 2), fill=color(200), stroke=color(255), ftype="w"),
                    clipfill(BLOB),
                    fillrect(0, 0, 9, 9, color(128)),
                    "start %s %s %s %s 0 0 0" % (src("bgr", 4, 4), f(1.0), color(255), matrix((w, 0, 0, -h, 0, h))),
                    "clipbox",
                ],
            )


def main():
    fills()
    strokes()
    knockout()
    clips()
    fillrects()
    getdibits()
    setdibits()
    stretches()
    images()
    misc()
    head = "# Written by ref/gen_cases.py, which says what is in here.\n"
    head += "".join("path %s %s\n" % (name, spec) for spec, name in PATHS.items())
    with open(sys.argv[1], "w") as out:
        out.write(head + "\n".join(MAIN) + "\n")
    with open(sys.argv[2], "w") as out:
        out.write(head + "\n".join(TRANSFORM) + "\n")
    sys.stderr.write(
        "%d cases, %d transform cases\n"
        % (sum(1 for l in MAIN if l == "end"), sum(1 for l in TRANSFORM if l == "end"))
    )


if __name__ == "__main__":
    main()
