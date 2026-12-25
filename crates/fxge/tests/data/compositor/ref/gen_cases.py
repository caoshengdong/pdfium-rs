#!/usr/bin/env python3
"""Writes cases.txt and pool.bin, the cases the C++ reference driver
(driver.cpp) and the Rust test (crates/fxge/tests/compositor_reference.rs)
both run.

usage: gen_cases.py cases.txt pool.bin

pool.bin is a block of made-up bytes that every case takes its scanlines
from, at offsets the case names: 4 in 10 of its bytes are one of 0, 1, 127,
128, 254, 255, the values at which the alpha arithmetic and the blend modes
turn, and the second half is laid out in short runs of one value, so that
gray pixels and equal neighbours are common.

cases.txt has one case a line:

  init DEST SRC ORDER
      CFX_ScanlineCompositor::Init(DEST, SRC, {}, 0, kNormal, ORDER); the
      driver records what it returned, one byte.

  line DEST SRC BLEND ORDER WIDTH SRC_LEFT MASK PAL DEST_OFF DEST_LEN
       SRC_OFF SRC_LEN CLIP_OFF CLIP_LEN
      Init(DEST, SRC, palette, MASK, BLEND, ORDER), recorded as above, then
      the Composite*Line of the source format, for WIDTH pixels, on
        dest_scan = pool[DEST_OFF .. DEST_OFF + DEST_LEN], copied,
        src_scan  = pool[SRC_OFF .. SRC_OFF + SRC_LEN],
        clip_scan = pool[CLIP_OFF .. CLIP_OFF + CLIP_LEN], no clip (the empty
                    span) when CLIP_LEN is 0,
      and the driver records the DEST_LEN bytes of dest_scan afterwards.
      DEST_LEN is longer than the row by a few bytes that must come out as
      they went in.

  DEST, SRC   invalid rgb1 rgb8 bgr bgrx mask1 mask8 bgra (FXDIB_Format)
  BLEND       0 to 15 (BlendMode, in the order of the specification)
  ORDER       0 or 1 (bRgbByteOrder)
  SRC_LEFT    the first bit of a 1bpp source; 0 for the others
  MASK        mask_color, eight hex digits
  PAL         -1 for the empty palette span, or the offset in the pool of
              the palette: 2 or 256 little-endian 32-bit words

The entry point follows from SRC: bgr, bgrx, bgra CompositeRgbBitmapLine;
rgb1, rgb8 CompositePalBitmapLine; mask8 CompositeByteMaskLine; mask1
CompositeBitMaskLine.

A clip is as long as the row, except in some byte-mask cases, where it is
shorter: CompositeByteMaskLine is the one entry point whose rows are defined
for that (GetAlphaWithSrc: a column past the end of the clip is not clipped).
"""

import random
import sys

rng = random.Random(20261225)

EDGES = [0, 1, 127, 128, 254, 255]
POOL_SIZE = 1 << 17


def pool_byte():
    if rng.random() < 0.4:
        return rng.choice(EDGES)
    return rng.randrange(256)


def make_pool():
    pool = bytearray()
    while len(pool) < POOL_SIZE // 2:
        pool.append(pool_byte())
    while len(pool) < POOL_SIZE:
        value = pool_byte()
        pool.extend([value] * rng.randint(1, 6))
    return bytes(pool[:POOL_SIZE])


DESTS = ["rgb8", "mask8", "bgr", "bgrx", "bgra"]
RGB_SRCS = ["bgr", "bgrx", "bgra"]
PAL_SRCS = ["rgb1", "rgb8"]
MASK_SRCS = ["mask8", "mask1"]
ALL_FORMATS = ["invalid", "rgb1", "rgb8", "bgr", "bgrx", "mask1", "mask8", "bgra"]
BYTES = {"rgb8": 1, "mask8": 1, "bgr": 3, "bgrx": 4, "bgra": 4}
WIDTHS = [1, 2, 3, 5, 7, 8, 9, 16, 17, 31, 33, 64, 100, 131]
SRC_LEFTS = [0, 0, 1, 2, 3, 5, 7, 8, 9, 13, 21, 64, 203]
MASK_ALPHAS = [0, 1, 127, 128, 254, 255, None]

lines = []


def offset(length):
    return rng.randrange(POOL_SIZE - length)


def orders(dest):
    # Init refuses bRgbByteOrder for the 8bpp destinations.
    return [0] if dest in ("rgb8", "mask8") else [0, 1]


def line(dest, src, blend, order, width, clip, mask=0, pal=False, src_left=0,
         clip_len=None):
    dest_len = width * BYTES[dest] + rng.choice([0, 1, 4, 5])
    if src in ("rgb1", "mask1"):
        src_len = (src_left + width + 7) // 8 + rng.choice([0, 1])
    else:
        src_left = 0
        src_len = width * BYTES[src] + rng.choice([0, 3])
    if not clip or width == 0:
        clip_len = 0
    elif clip_len is None:
        clip_len = width + rng.choice([0, 2])
    pal_off = -1
    if pal:
        pal_off = offset(4 * (2 if src == "rgb1" else 256))
    lines.append("line %s %s %d %d %d %d %08x %d %d %d %d %d %d %d" % (
        dest, src, blend, order, width, src_left, mask, pal_off,
        offset(dest_len), dest_len, offset(src_len), src_len,
        offset(clip_len), clip_len))


def mask_color(alpha):
    if alpha is None:
        alpha = rng.randrange(256)
    return (alpha << 24) | (pool_byte() << 16) | (pool_byte() << 8) | pool_byte()


def main():
    cases_path, pool_path = sys.argv[1], sys.argv[2]
    with open(pool_path, "wb") as f:
        f.write(make_pool())

    # What Init makes of every pair of formats.
    for dest in ALL_FORMATS:
        for src in ALL_FORMATS:
            for order in (0, 1):
                lines.append("init %s %s %d" % (dest, src, order))

    for dest in DESTS:
        for order in orders(dest):
            for blend in range(16):
                for clip in (False, True):
                    # Bitmap sources: two rows of different widths each.
                    for src in RGB_SRCS:
                        for _ in range(2):
                            line(dest, src, blend, order, rng.choice(WIDTHS), clip)
                    # Palette sources: the default palette and one given.
                    for src in PAL_SRCS:
                        for pal in (False, True):
                            line(dest, src, blend, order, rng.choice(WIDTHS), clip,
                                 pal=pal, src_left=rng.choice(SRC_LEFTS))
                    # Mask sources: every alpha of the mask colour.
                    for src in MASK_SRCS:
                        for alpha in MASK_ALPHAS:
                            line(dest, src, blend, order, rng.choice(WIDTHS), clip,
                                 mask=mask_color(alpha),
                                 src_left=rng.choice(SRC_LEFTS))

    # The normal blend mode is what most of a page is drawn with, and it has
    # rows of its own (plain copies, an opaque mask colour without clip):
    # more rows of it.
    for dest in DESTS:
        for order in orders(dest):
            for src in RGB_SRCS + PAL_SRCS + MASK_SRCS:
                for clip in (False, True):
                    for i in range(6):
                        line(dest, src, 0, order, rng.choice(WIDTHS), clip,
                             mask=mask_color(255 if i < 3 else None),
                             pal=bool(i & 1), src_left=rng.choice(SRC_LEFTS))

    # Long rows of every pair: a BGRA source onto a mask is given to the
    # Highway kernel from 128 pixels on, and long rows hold more of the
    # combinations of alphas.
    for dest in DESTS:
        for order in orders(dest):
            for src in RGB_SRCS + PAL_SRCS + MASK_SRCS:
                for blend in (0, 1, 9, 12, 13, 14, 15):
                    for clip in (False, True):
                        line(dest, src, blend, order, rng.choice([127, 128, 129, 300]),
                             clip, mask=mask_color(None), pal=bool(blend & 1),
                             src_left=rng.choice(SRC_LEFTS))

    # Empty rows.
    for dest in DESTS:
        for order in orders(dest):
            for src in RGB_SRCS + PAL_SRCS + MASK_SRCS:
                for clip in (False, True):
                    line(dest, src, 0, order, 0, clip, mask=mask_color(None))

    # A byte mask under a clip that ends before the row does.
    for dest in DESTS:
        for order in orders(dest):
            for blend in (0, 3, 13):
                for width in (5, 40):
                    line(dest, "mask8", blend, order, width, True,
                         mask=mask_color(rng.choice([255, 128, None])),
                         clip_len=rng.randrange(1, width))

    with open(cases_path, "w") as f:
        f.write("# Cases for the scanline compositor reference comparison;"
                " written by gen_cases.py.\n")
        for l in lines:
            f.write(l + "\n")


main()
