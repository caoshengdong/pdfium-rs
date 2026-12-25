#!/usr/bin/env python3
"""Writes the cases of the stretch engine reference to stdout.

A case is one line:

    <mode> <src> <src_w> <src_h> <dest_w> <dest_h> <l> <t> <r> <b> <opts> <seed> [<dest>]

- mode: S stretches through CFX_ImageStretcher into a CFX_BitmapStorer, as
  CFX_DIBBase::StretchTo() does, so that the format of the result and its
  palette are the stretcher's. E makes a CStretchEngine with the destination
  format <dest> itself, for the combinations of formats that the stretcher
  never asks for and the engine still carries out.
- src: the source, a CFX_DIBitmap. mask1, rgb1, rgb1p, mask8, rgb8, rgb8p,
  bgr, bgrx, bgra; a p at the end is a palette.
- dest_w, dest_h: the size the source is stretched to. Negative mirrors.
- l t r b: the clip rectangle, the part of the stretched image that is made.
- opts: FXDIB_ResampleOptions as bits. 1 bInterpolateBilinear, 2 bHalftone,
  4 bNoSmoothing, 8 bLossy.
- seed: of the generator that fills the palette and the pixels of the
  source. The driver and the Rust test have the same generator: xorshift32,
  one byte in four taken from 0, 1, 127, 128, 254, 255, and every fourth
  pixel of a kBgra source made transparent.

Every source format is stretched at every size pair with every set of
options; the mirroring and the clip change from case to case so that every
combination of them is met for every format. Then come the engine's own
combinations, sources of a million pixels and more (which CFX_ImageStretcher
does not stretch in Start() but leaves to Continue()), and what cannot be
stretched.
"""

SOURCES = ["mask1", "rgb1", "rgb1p", "mask8", "rgb8", "rgb8p", "bgr", "bgrx", "bgra"]

# (src_w, src_h, dest_w, dest_h)
SIZES = [
    (13, 9, 13, 9),      # the same size
    (13, 9, 31, 22),     # larger
    (37, 29, 11, 7),     # smaller
    (9, 33, 29, 8),      # wider and lower
    (41, 7, 12, 19),     # narrower and higher
    (16, 5, 16, 13),     # only higher
    (40, 11, 9, 11),     # only narrower
    (100, 64, 3, 2),     # much smaller
    (1, 1, 7, 5),        # from one pixel
    (2, 3, 1, 1),        # to one pixel
    (33, 17, 32, 16),    # nearly the same size
]

OPTIONS = [0, 1, 2, 4, 8, 5, 3, 12]

FLIPS = [(1, 1), (-1, 1), (1, -1), (-1, -1)]


def clips(w, h):
    """The clip rectangles tried for a destination of w by h pixels."""
    result = [(0, 0, w, h)]
    # An inner part.
    l, t = w // 3, h // 4
    r, b = max(l + 1, w - w // 4), max(t + 1, h - h // 3)
    result.append((l, t, r, b))
    # The right bottom corner and a little more than the image has.
    result.append((w // 2, h // 2, w + 2, h + 1))
    # The left top corner and a little before it.
    result.append((-2, -1, max(1, w // 2), max(1, h // 2)))
    return result


def main():
    cases = []

    def add(mode, src, sw, sh, dw, dh, clip, opts, dest=None):
        seed = (len(cases) + 1) * 2654435761 % (1 << 32) | 1
        line = f"{mode} {src} {sw} {sh} {dw} {dh} {clip[0]} {clip[1]} {clip[2]} {clip[3]} {opts} {seed}"
        if dest:
            line += " " + dest
        cases.append(line)

    n = 0
    for src in SOURCES:
        for sw, sh, dw, dh in SIZES:
            for opts in OPTIONS:
                fx, fy = FLIPS[n % 4]
                clip = clips(dw, dh)[(n // 4) % 4]
                add("S", src, sw, sh, fx * dw, fy * dh, clip, opts)
                n += 1

    # Every mirroring with every clip, for every format.
    for src in SOURCES:
        for i, (fx, fy) in enumerate(FLIPS):
            for j, clip in enumerate(clips(23, 17)):
                opts = OPTIONS[(i * 4 + j) % len(OPTIONS)]
                add("S", src, 19, 14, fx * 23, fy * 17, clip, opts)
                add("S", src, 45, 38, fx * 23, fy * 17, clip, opts)

    # What the engine does when it is asked for a format that the stretcher
    # would not ask for.
    engine = [
        ("rgb8p", "bgr"), ("rgb8p", "bgrx"), ("rgb8p", "mask8"), ("rgb8p", "rgb8"),
        ("mask8", "rgb8"), ("rgb8", "mask8"), ("mask1", "rgb8"), ("rgb1", "mask8"),
        ("rgb1p", "mask8"), ("bgr", "bgr"), ("bgrx", "bgrx"), ("bgrx", "bgr"),
        ("bgra", "bgra"),
    ]
    for src, dest in engine:
        for k, (sw, sh, dw, dh) in enumerate(SIZES[:7]):
            fx, fy = FLIPS[k % 4]
            clip = clips(dw, dh)[k % 2]
            add("E", src, sw, sh, fx * dw, fy * dh, clip, OPTIONS[k % len(OPTIONS)], dest)

    # A million pixels and more.
    add("S", "mask1", 4000, 260, 20, 13, (0, 0, 20, 13), 0)
    add("S", "rgb1p", 2048, 500, -31, 9, (3, 1, 30, 9), 1)
    add("S", "mask8", 1250, 801, 10, 12, (0, 0, 10, 12), 4)
    add("S", "bgr", 1024, 1000, 16, -15, (0, 0, 16, 15), 0)
    add("S", "bgra", 1000, 1001, 2000, 3, (990, 0, 1010, 3), 0)

    # Nothing to stretch to, or nothing to make.
    add("S", "bgr", 5, 5, 0, 7, (0, 0, 4, 7), 0)
    add("S", "bgr", 5, 5, 7, 0, (0, 0, 7, 4), 0)
    add("S", "bgr", 5, 5, 7, 7, (0, 0, 0, 7), 0)
    add("S", "bgr", 5, 5, 7, 7, (4, 0, 2, 7), 0)
    add("S", "mask8", 5, 5, 7, 7, (0, 3, 7, 3), 0)
    # A clip that is beside the image.
    add("S", "bgra", 100, 50, -100, 50, (100, 0, 200, 50), 0)
    add("S", "bgra", 100, 50, 100, 50, (100, 0, 200, 50), 0)
    add("S", "bgr", 100, 50, 100, -50, (0, 25, 100, 75), 4)
    add("S", "mask8", 20, 10, 20, 30, (0, 30, 20, 34), 1)
    # A size that is not allowed.
    add("S", "mask8", 4, 4, 1048577, 4, (0, 0, 8, 4), 0)
    add("S", "mask8", 4, 4, 1048576, 4, (0, 0, 8, 4), 0)
    add("S", "mask8", 4, 4, 4, -1048577, (0, 0, 4, 8), 0)

    print("\n".join(cases))


if __name__ == "__main__":
    main()
