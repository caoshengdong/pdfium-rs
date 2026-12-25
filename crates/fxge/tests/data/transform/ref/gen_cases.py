#!/usr/bin/env python3
"""Writes the cases of the image transformer reference to stdout.

A case is one line:

    <src> <src_w> <src_h> <a> <b> <c> <d> <e> <f> <clip> <opts> <seed>

- src: the source, a CFX_DIBitmap. mask1, rgb1, rgb1p, mask8, rgb8, rgb8p,
  bgr, bgrx, bgra; a p at the end is a palette.
- a b c d e f: the matrix that maps the unit square to the device, each
  number as the eight hexadecimal digits of its bits as a float, so that
  the driver and the Rust test are given the same floats.
- clip: the device rectangle that is made, as l,t,r,b, or - for none.
- opts: FXDIB_ResampleOptions as bits. 1 bInterpolateBilinear, 2 bHalftone,
  4 bNoSmoothing, 8 bLossy.
- seed: of the generator that fills the palette and the pixels of the
  source, which is the one of the stretch engine reference
  (../../stretch/ref/gen_cases.py).

Every source format meets every matrix four times: without a clip, with a
clip inside the result, and with clips that leave the result at the left top
and at the right bottom. The options and the size of the source change from
case to case, so that every option meets every kind of clip for every
format. The matrices are of the three kinds the transformer tells apart
(only scaling, a quarter turn, anything else) and of what lies at the limits
between them. Then come: every set of options with every format for one
matrix of each kind, clips that leave nothing, sources of a million pixels
and more (which are stretched in Continue() and not in the constructor), and
matrices whose dimensions are out of range.
"""

import math
import struct

SOURCES = ["mask1", "rgb1", "rgb1p", "mask8", "rgb8", "rgb8p", "bgr", "bgrx", "bgra"]

SIZES = [(7, 5), (16, 11), (3, 4), (25, 2), (1, 1)]

OPTIONS = [0, 1, 2, 4, 8, 5]


def f32(value):
    """The float nearest to value."""
    return struct.unpack("<f", struct.pack("<f", value))[0]


def bits(value):
    return "%08x" % struct.unpack("<I", struct.pack("<f", value))[0]


def rot(degrees, sx, sy, e, f, flip=True):
    """The unit square scaled to sx by sy and turned; with flip the image is
    upright in a device whose y grows downwards, as the images of a page."""
    s, c = math.sin(math.radians(degrees)), math.cos(math.radians(degrees))
    if flip:
        return (sx * c, sx * s, sy * s, -sy * c, e, f)
    return (sx * c, sx * s, -sy * s, sy * c, e, f)


MATRICES = [
    # Only scaling: CFX_ImageTransformer::StretchType::kNormal.
    (12, 0, 0, -9, 0, 9),
    (12, 0, 0, 9, 0, 0),
    (-12, 0, 0, -9, 12, 9),
    (-12, 0, 0, 9, 12, 0),
    (10.3, 0, 0, -7.6, 2.4, 11.7),
    (3.5, 0, 0, -2.2, 0.3, 0.6),
    (20, 0, 0, -1, -3.5, 4.5),
    (0.6, 0, 0, -0.7, 5.2, 5.9),
    (5, 0, 0, -4, -2.5, 2.5),
    (-6.5, 0, 0, 7.5, 3.25, -3.75),
    # b and c under kFix16.
    (12, 0.04, -0.03, -9, 1.25, 10.5),
    (12, 0.049, 0.049, 9, -6.5, -4.5),
    # A quarter turn: kRotate.
    (0, 9, 12, 0, 0, 0),
    (0, -9, 12, 0, 0, 9),
    (0, 9, -12, 0, 12, 0),
    (0, -9, -12, 0, 12, 9),
    (0.3, 9, 12, -0.4, 1.5, 2.5),
    (-0.2, -7.5, 10.25, 0.3, 3.3, 9.9),
    (0, 5, 4, 0, -2, -3),
    (0.44, 9, 12, 0.4, 0, 0),
    # Just not a quarter turn: a at b / 20, d at 0.5.
    (0.45, 9, 12, 0.4, 0, 0),
    (0.3, 9, 12, 0.5, 0, 0),
    # Anything else: kOther.
    (12, 0.05, 0.05, -9, 0, 9),
    rot(30, 13, 9, 4.5, 8.25),
    rot(45, 13, 9, 0, 0),
    rot(135, 13, 9, 9.75, 7.5),
    rot(-60, 9, 13, -0.5, 6.125),
    rot(200, 11, 6, 12.3, 3.3),
    rot(30, 13, 9, 4.5, 0.25, flip=False),
    rot(77, 6, 14, 3.1, -2.9, flip=False),
    rot(180.5, 12, 9, 12, 0.5),
    (12, 0, 5, -9, 0, 9),
    (12, 4, 0, -9, 0.5, 9.5),
    (12, 4, 5, 9, -7.25, -3.75),
    (-7, 3, 2, 8, 6.6, -1.4),
    (22, 15, -15, 22, 15.5, 0.5),
    (1.2, 0.9, -0.9, 1.2, 3.5, 3.5),
    (0.4, 0.3, -0.3, 0.4, 0.2, 0.2),
    (2.5, 0.2, 0.3, -17.5, 0.5, 17.25),
    # Nearly singular, and singular.
    (10, 10, 10.00001, 10, 0, 0),
    (8, 4, 4.0001, 2, 1, 1),
    (5, 5, 5, 5, 0, 0),
    # Nothing to draw: no area, no width, no height.
    (0, 0, 0, 0, 10, 20),
    (12, 3, 0, 0, 1, 1),
    (0, 0, 5, 7, 1, 1),
]

# One matrix of each kind, for every set of options with every format.
CROSS = [
    (10.3, 0, 0, -7.6, 2.4, 11.7),
    (0.3, 9, 12, -0.4, 1.5, 2.5),
    rot(30, 13, 9, 4.5, 8.25),
]


def bounds(m):
    """About the rectangle the unit square is mapped to."""
    a, b, c, d, e, f = [f32(v) for v in m]
    xs = [e, a + e, c + e, a + c + e]
    ys = [f, b + f, d + f, b + d + f]
    return (math.floor(min(xs)), math.floor(min(ys)), math.ceil(max(xs)), math.ceil(max(ys)))


def clip_for(m, kind):
    if kind == 0:
        return None
    l, t, r, b = bounds(m)
    w, h = r - l, b - t
    if kind == 1:
        cl, ct = l + w // 4, t + h // 4
        return (cl, ct, max(cl + 1, r - w // 4), max(ct + 1, b - h // 3))
    if kind == 2:
        return (l - 3, t - 2, l + w // 2 + 1, t + h // 2 + 1)
    if kind == 3:
        return (l + w // 3, t + h // 2, r + 2, b + 5)
    # Beside the result.
    return (r + 3, t, r + 9, b)


def main():
    cases = []

    def add(src, size, m, clip, opts):
        seed = (len(cases) + 1) * 2654435761 % (1 << 32) | 1
        matrix = " ".join(bits(v) for v in m)
        clip = "-" if clip is None else ",".join(str(v) for v in clip)
        cases.append(f"{src} {size[0]} {size[1]} {matrix} {clip} {opts} {seed}")

    i = 0
    for src in SOURCES:
        for m in MATRICES:
            for kind in range(4):
                opts = OPTIONS[(i + kind) % len(OPTIONS)]
                size = SIZES[(i * 4 + kind) % len(SIZES)]
                add(src, size, m, clip_for(m, kind), opts)
            i += 1

    for src in SOURCES:
        for k, m in enumerate(CROSS):
            for j, opts in enumerate(OPTIONS + [3, 12, 15]):
                add(src, SIZES[(j + k) % 2], m, clip_for(m, (j + k) % 3), opts)

    # Clips that leave nothing, and an empty and a turned-over clip.
    for src in ["mask8", "rgb8p", "bgra"]:
        for m in CROSS:
            add(src, (7, 5), m, clip_for(m, 4), 0)
            l, t, r, b = bounds(m)
            add(src, (7, 5), m, (l + 2, t + 2, l + 2, b), 0)
            add(src, (7, 5), m, (r - 2, b - 1, l + 3, t + 2), 0)

    # A large result of which a clip takes a small part.
    for src in ["mask1", "rgb1p", "mask8", "rgb8", "bgr", "bgra"]:
        add(src, (16, 11), (300, 200, -200, 300, -100, -50), (-90, 120, -76, 131), 0)
        add(src, (16, 11), (300, 200, -200, 300, -100, -50), (-310, 190, -295, 204), 1)
        add(src, (16, 11), (500, 0, 0, -400, -100, 300), (150, 90, 163, 99), 0)
        add(src, (16, 11), (0, -400, 500, 0, -100, 300), (150, 90, 163, 99), 4)

    # A million pixels and more: the stretcher does not stretch in Start().
    add("mask8", (1250, 801), rot(30, 13, 9, 4.5, 8.25), None, 0)
    add("bgr", (1024, 1000), (0, 9, 12, 0, 0, 0), None, 0)
    add("bgra", (1000, 1001), (10.3, 0, 0, -7.6, 2.4, 11.7), (3, 5, 11, 11), 1)
    add("rgb1p", (2048, 500), rot(-60, 9, 13, -0.5, 6.125), None, 4)

    # CFXImageTransformerTest.OverflowingDimensions, and more of the kind.
    clip = (0, 0, 10, 10)
    for src in ["mask8", "bgra"]:
        add(src, (2, 2), (10, 0, 0, -2147483648.0, 0, 1000000000.0), clip, 0)
        add(src, (2, 2), (10, 0, 0, 2147483648.0, 0, -1000000000.0), clip, 0)
        add(src, (2, 2), (2147483648.0, 0, 0, 10, -1000000000.0, 0), clip, 0)
        add(src, (2, 2), (-2147483648.0, 0, 0, 10, 1000000000.0, 0), clip, 0)
        add(src, (2, 2), (1.6e9, 1.6e9, 0, 10, 0, 0), clip, 0)
        add(src, (2, 2), (10, 0, 1.6e9, 1.6e9, 0, 0), clip, 0)
        add(src, (2, 2), (3e9, 0, 0, -3e9, -1.5e9, 1.5e9), clip, 0)
        # The largest dimensions that are allowed, and the first that are not.
        add(src, (2, 2), (1048576, 0, 0, -1048576, -500000, 500000), clip, 0)
        add(src, (2, 2), (1048577, 0, 0, -1048576, -500000, 500000), clip, 0)
        add(src, (2, 2), (1048576, 0, 0, 1048577, -500000, -500000), clip, 0)
        add(src, (2, 2), (741455, 741455, 741455, -741455, -700000, 5), clip, 0)
        add(src, (2, 2), (741456, 741456, 741455, -741455, -700000, 5), clip, 0)
        add(src, (2, 2), (741455, 741455, 741456, -741456, -700000, 5), clip, 0)

    print("\n".join(cases))


if __name__ == "__main__":
    main()
