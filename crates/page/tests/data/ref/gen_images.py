#!/usr/bin/env python3
"""Writes the cases of the reference test for images: ../cases_images.txt.

usage: gen_images.py > ../cases_images.txt
       gen_images.py --random <number> <seed>

Needs Pillow, whose JPEG and CCITT encoders make some of the data. With
--random, images with dictionaries and data put together at random are
written instead, to run both programs over; see compare_random.sh.
"""

import io
import os
import random
import sys
import zlib

from PIL import Image

JBIG2 = os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "../../../../jbig2/tests/data"
)

HEADER = """\
# Cases for images, written by ref/gen_images.py. ref/driver_images.cpp runs
# them through PDFium, tests/images.rs through this crate; each prints one line.
#
#   img object ; form resources ; page resources ; width height family mask
#       An image: its stream, the resources it is loaded with, the size it is
#       drawn at (0 0: any), the colour space of the group (the number of
#       CPDF_ColorSpace::Family) and whether it is for a soft mask.
#
# Objects are written as in cases.txt.
#
# Answer: the bitmap, its matte colour, and its mask, which is a bitmap too. A
# bitmap is 0 if there is none; else 1, the format (FXDIB_Format in hex),
# width, height, pitch, the palette, and the lines without what fills them up
# to the pitch. A palette is "-" if there is none, two colours, or # and the
# hash of its colours; lines are x and hex digits, or # and their hash if
# they take more than 256 bytes. The hash is FNV-1a with 64 bits.
"""


def hx(data):
    return "<" + bytes(data).hex() + ">"


def pattern(n, seed=1):
    """Bytes without much regularity."""
    out, x = [], seed * 2654435761 % 2**32 or 1
    for _ in range(n):
        x ^= x << 13 & 0xFFFFFFFF
        x ^= x >> 17
        x ^= x << 5 & 0xFFFFFFFF
        out.append(x >> 8 & 255)
    return bytes(out)


def rows(w, comps, bpc, h):
    return (w * comps * bpc + 7) // 8 * h


def runlength(data):
    out = bytearray()
    for i in range(0, len(data), 100):
        piece = data[i : i + 100]
        out += bytes([len(piece) - 1]) + piece
    return bytes(out) + b"\x80"


def runlength_runs(data):
    out = bytearray()
    for b in data:
        out += bytes([254, b])
    return bytes(out) + b"\x80"


def lzw(data):
    """LZW with nine bits a code: cleared before the codes get longer."""
    codes = []
    for i, b in enumerate(data):
        if i % 200 == 0:
            codes.append(256)
        codes.append(b)
    codes.append(257)
    bits = "".join(f"{c:09b}" for c in codes)
    bits += "0" * (-len(bits) % 8)
    return bytes(int(bits[i : i + 8], 2) for i in range(0, len(bits), 8))


def png_predict(data, line, bpp):
    """The PNG predictors, one after another."""
    out, prev = bytearray(), bytes(line)
    for y in range(len(data) // line):
        cur = data[y * line : (y + 1) * line]
        kind = y % 5
        out.append(kind)
        for x in range(line):
            a = cur[x - bpp] if x >= bpp else 0
            b = prev[x]
            c = prev[x - bpp] if x >= bpp else 0
            p = a + b - c
            pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
            paeth = a if pa <= pb and pa <= pc else b if pb <= pc else c
            guess = [0, a, b, (a + b) // 2, paeth][kind]
            out.append(cur[x] - guess & 255)
        prev = cur
    return bytes(out)


def picture(mode, w, h, seed=3):
    """A smooth picture with something in it, for the JPEG encoder."""
    n = len(mode) if mode != "L" else 1
    data = bytearray()
    for y in range(h):
        for x in range(w):
            for c in range(n):
                v = x * 200 // w + y * 55 // h if c % 2 == 0 else 255 - y * 200 // h
                if (x // 5 + y // 7 + c * seed) % 4 == 0:
                    v = 255 - v
                data.append(v & 255)
    return Image.frombytes(mode, (w, h), bytes(data))


def jpeg(mode, w, h, **options):
    out = io.BytesIO()
    picture(mode, w, h).save(out, "JPEG", quality=85, **options)
    return out.getvalue()


def jpeg_size(data, w, h):
    """The JPEG file with another size in its header."""
    for marker in (b"\xff\xc0", b"\xff\xc2"):
        at = data.find(marker)
        if at >= 0:
            return (data[: at + 5] + h.to_bytes(2, "big") + w.to_bytes(2, "big")
                    + data[at + 9 :])
    raise ValueError


def fax(w, h, kind):
    """The picture of `h` lines, as the CCITT encoder of libtiff has it."""
    image = Image.new("1", (w, h))
    for y in range(h):
        for x in range(w):
            image.putpixel((x, y), 255 * ((x // 3 + y // 2) % 3 == 0 or x == y))
    out = io.BytesIO()
    image.save(out, "TIFF", compression=kind, tiffinfo={278: h, 266: 1})
    data = out.getvalue()
    tags = Image.open(io.BytesIO(data)).tag_v2
    (start,), (size,) = tags[273], tags[279]
    return data[start : start + size]


def jb2(name):
    with open(os.path.join(JBIG2, name), "rb") as f:
        return f.read()


out = []


def section(title):
    out.append("")
    out.append("# " + title)


def stream(data, w, h, bpc, cs, more=""):
    size = "" if w is None else f"/Width {w} /Height {h} "
    bits = "" if bpc is None else f"/BitsPerComponent {bpc} "
    space = "" if cs is None else f"/ColorSpace {cs} "
    return f"stream {hx(data)} << /Subtype /Image {size}{bits}{space}{more} >>"


def img(stream, form="null", page="null", options="0 0 0 0"):
    out.append(f"img {stream} ; {form} ; {page} ; {options}")


PAL2 = "<ff0000 00ff00>".replace(" ", "")
PAL4 = "<102030405060708090a0b0c0>"
PAL16 = hx(pattern(48, 7))
LAB = "[ /Lab << /WhitePoint [ 0.9505 1 1.089 ] /Range [ -100 100 -100 100 ] >> ]"
CALRGB = "[ /CalRGB << /WhitePoint [ 0.9505 1 1.089 ] /Gamma [ 1.8 1.8 1.8 ] >> ]"
CALGRAY = "[ /CalGray << /WhitePoint [ 0.9505 1 1.089 ] /Gamma 2.2 >> ]"
TINT = "<< /FunctionType 2 /Domain [ 0 1 ] /C0 [ 1 1 1 ] /C1 [ 0.9 0.1 0.3 ] /N 1 >>"
SEP = f"[ /Separation /Spot /DeviceRGB {TINT} ]"
SEPALL = f"[ /Separation /All /DeviceRGB {TINT} ]"
TINT2 = ('stream "{ exch pop dup 0.5 mul dup }" << /FunctionType 4 '
         "/Domain [ 0 1 0 1 ] /Range [ 0 1 0 1 0 1 ] >>")
DEVN = f"[ /DeviceN [ /A /B ] /DeviceRGB {TINT2} ]"
ICC3 = "[ /ICCBased stream <00> << /N 3 /Alternate /DeviceRGB >> ]"
ICC1 = "[ /ICCBased stream <00> << /N 1 >> ]"
ICC4 = "[ /ICCBased stream <00> << /N 4 >> ]"

# name, components, an inverted Decode for it
SPACES = {
    "gray": ("/DeviceGray", 1),
    "rgb": ("/DeviceRGB", 3),
    "cmyk": ("/DeviceCMYK", 4),
    "calgray": (CALGRAY, 1),
    "calrgb": (CALRGB, 3),
    "lab": (LAB, 3),
    "sep": (SEP, 1),
    "sepall": (SEPALL, 1),
    "devn": (DEVN, 2),
    "icc3": (ICC3, 3),
    "icc1": (ICC1, 1),
    "icc4": (ICC4, 4),
    "indexed2": (f"[ /Indexed /DeviceRGB 1 {PAL2} ]", 1),
    "indexed4": (f"[ /Indexed /DeviceRGB 3 {PAL4} ]", 1),
    "indexed16": (f"[ /Indexed /DeviceRGB 15 {PAL16} ]", 1),
    "indexedcmyk": (f"[ /Indexed /DeviceCMYK 2 {PAL4} ]", 1),
    "indexedlab": (f"[ /Indexed {LAB} 3 {PAL4} ]", 1),
}


def decode(comps, low, high):
    return "/Decode [ " + f"{low} {high} " * comps + "]"


def key(comps, low, high):
    return "/Mask [ " + f"{low} {high} " * comps + "]"


def fixed():
    section("Every colour space with every number of bits")
    for name, (cs, comps) in SPACES.items():
        for bpc in (1, 2, 4, 8, 16):
            data = pattern(rows(7, comps, bpc, 3), bpc)
            img(stream(data, 7, 3, bpc, cs))
            top = 2**bpc - 1
            indexed = name.startswith("indexed")
            img(stream(data, 7, 3, bpc, cs,
                       decode(comps, top if indexed else 1, 0)))
            img(stream(data, 7, 3, bpc, cs, decode(comps, "0.25", "0.75")))
            img(stream(data, 7, 3, bpc, cs, key(comps, top // 4, top // 2)))
            img(stream(data, 7, 3, bpc, cs,
                       decode(comps, 1, 0) + " " + key(comps, 0, top // 2)))

    section("A soft mask of a DeviceCMYK group, and other groups")
    for name, (cs, comps) in SPACES.items():
        data = pattern(rows(7, comps, 8, 3), 5)
        for options in ("0 0 3 1", "0 0 3 0", "0 0 2 1"):
            img(stream(data, 7, 3, 8, cs), options=options)

    section("Bits, sizes and colour spaces that are wrong or missing")
    data = pattern(64, 9)
    for bpc in (None, 0, 3, 5, 7, 9, 12, 15, 17, 32, -1):
        img(stream(data, 5, 3, bpc, "/DeviceRGB"))
        img(stream(data, 5, 3, bpc, "/DeviceGray"))
        img(stream(runlength(data), 5, 3, bpc, "/DeviceGray",
                   "/Filter /RunLengthDecode"))
        img(stream(data, 5, 3, bpc, None, "/ImageMask true"))
    for w, h in ((0, 3), (3, 0), (-1, 3), (3, -1), (131073, 1), (1, 131073),
                 (131072, 1), (5, 100000), (100000, 100000), (None, None)):
        img(stream(data, w, h, 8, "/DeviceGray"))
        img(stream(data, w, h, 1, "/DeviceGray"))
        img(stream(data, w, h, 8, "/DeviceRGB"))
    for cs in (None, "/Pattern", "/Nothing", "5", "[ ]", "[ /Indexed ]", "null",
               "/G", "/RGB", "/CMYK", "[ /ICCBased 5 ]",
               "[ /ICCBased stream <00> << /N 5 >> ]"):
        img(stream(data, 5, 3, 8, cs))
        img(stream(data, 5, 3, 1, cs))
    page = f"<< /ColorSpace << /Cs {SEP} /DefaultGray {CALGRAY} /DefaultRGB {LAB} >> >>"
    for cs in ("/Cs", "/DeviceGray", "/DeviceRGB", "/DeviceCMYK"):
        img(stream(data, 5, 3, 8, cs), page=page)
        img(stream(data, 5, 3, 8, cs), form=page)
        img(stream(data, 5, 3, 8, cs), form=page, page="<< /ColorSpace << >> >>")

    section("Data that is too short, or missing")
    for cs, comps in (SPACES["gray"], SPACES["rgb"], SPACES["cmyk"],
                      SPACES["indexed16"]):
        for bpc in (1, 4, 8, 16):
            line = rows(9, comps, bpc, 1)
            for size in (0, 1, line - 1, line, line + 1, 3 * line - 1):
                data = pattern(max(size, 0), 11)
                img(stream(data, 9, 3, bpc, cs))
                img(stream(data, 9, 3, bpc, cs, key(comps, 0, 1)))
                img(stream(zlib.compress(data), 9, 3, bpc, cs,
                           "/Filter /FlateDecode"))

    section("Image masks")
    data = pattern(rows(11, 1, 1, 4), 13)
    for more in ("", "/Decode [ 0 1 ]", "/Decode [ 1 0 ]", "/Decode [ 1 ]",
                 "/Decode 1", "/Decode [ 0.5 0 ]", "/Mask [ 0 0 ]"):
        for bpc in (None, 1, 8):
            for cs in (None, "/DeviceGray", "/DeviceRGB"):
                img(stream(data, 11, 4, bpc, cs, "/ImageMask true " + more))
    img(stream(data, 11, 4, 1, "/DeviceGray", "/ImageMask 1"))
    img(stream(data, 11, 4, 1, "/DeviceGray", "/ImageMask false"))

    section("Decode and colour key arrays that are wrong")
    data = pattern(rows(6, 3, 8, 2), 17)
    for more in ("/Decode [ 1 0 ]", "/Decode [ ]", "/Decode [ 0 1 0 1 0 1 0 1 ]",
                 "/Decode 5", "/Decode [ 0 2 -1 1 0.5 0.5 ]",
                 "/Decode [ 0 1e10 0 -1e10 0 nan ]",
                 "/Mask [ 1 2 ]", "/Mask [ ]", "/Mask 5", "/Mask /None",
                 "/Mask [ 0 255 0 255 0 255 ]", "/Mask [ -5 300 10 5 0 128 ]",
                 "/Mask [ 0 1e10 0 255 -1e10 255 ]",
                 "/Mask [ 0 128 0 128 0 128 0 128 ]"):
        img(stream(data, 6, 2, 8, "/DeviceRGB", more))
        img(stream(data, 6, 2, 8, "/DeviceGray", more))
        img(stream(data, 6, 2, 4, "/DeviceRGB", more))

    section("Masks and soft masks")
    base = pattern(rows(6, 3, 8, 4), 19)
    masks = [
        stream(pattern(rows(6, 1, 8, 4), 21), 6, 4, 8, "/DeviceGray"),
        stream(pattern(rows(6, 1, 8, 4), 21), 6, 4, 8, "/DeviceGray",
               "/Matte [ 0.5 0.25 1 ]"),
        stream(pattern(rows(6, 1, 8, 4), 21), 6, 4, 8, "/DeviceGray",
               "/Matte [ 0.5 ]"),
        stream(pattern(rows(6, 1, 8, 4), 21), 6, 4, 8, "/DeviceGray",
               "/Matte [ 2 -1 1e10 ]"),
        stream(pattern(rows(12, 1, 1, 9), 23), 12, 9, 1, None, "/ImageMask true"),
        stream(pattern(rows(12, 1, 1, 9), 23), 12, 9, 1, None,
               "/ImageMask true /Decode [ 1 0 ]"),
        stream(pattern(rows(12, 1, 1, 9), 23), 12, 9, 1, "/DeviceGray"),
        stream(pattern(rows(12, 3, 8, 9), 23), 12, 9, 8, "/DeviceRGB"),
        stream(pattern(5), 12, 9, 3, "/DeviceRGB"),
        stream(b"", 12, 9, 8, "/DeviceGray"),
        stream(pattern(30), 0, 9, 8, "/DeviceGray"),
        stream(pattern(rows(6, 1, 8, 4), 21), 6, 4, 8, "/DeviceGray",
               "/SMask " + stream(pattern(24), 6, 4, 8, "/DeviceGray")),
        "5",
    ]
    for mask in masks:
        for name in ("SMask", "Mask"):
            for cs, comps in (SPACES["rgb"], SPACES["gray"], SPACES["cmyk"],
                              SPACES["lab"]):
                if cs != "/DeviceRGB" and "Matte" not in mask:
                    continue
                img(stream(base + base, 6, 4, 8, cs, f"/{name} {mask}"))
    img(stream(base, 6, 4, 8, "/DeviceRGB", f"/SMask {masks[0]} /Mask {masks[4]}"))
    img(stream(base, 6, 4, 8, "/DeviceRGB", f"/SMask {masks[0]} /Mask [ 0 9 0 9 0 9 ]"))
    img(stream(base, 6, 4, 1, None, f"/ImageMask true /SMask {masks[0]}"))

    section("Flate, LZW, run lengths and more than one filter")
    for cs, comps in (SPACES["gray"], SPACES["rgb"], SPACES["cmyk"]):
        for bpc in (1, 4, 8, 16):
            line = rows(10, comps, bpc, 1)
            data = pattern(line * 6, 25)
            png = png_predict(data, line, max(1, comps * bpc // 8))
            columns = f"/Columns 10 /Colors {comps} /BitsPerComponent {bpc}"
            for name, pack in (("FlateDecode", zlib.compress), ("LZWDecode", lzw),
                               ("RunLengthDecode", runlength),
                               ("RunLengthDecode", runlength_runs)):
                img(stream(pack(data), 10, 6, bpc, cs, f"/Filter /{name}"))
                if name == "RunLengthDecode":
                    continue
                img(stream(pack(png), 10, 6, bpc, cs,
                           f"/Filter /{name} /DecodeParms << /Predictor 15 {columns} >>"))
                img(stream(pack(data), 10, 6, bpc, cs,
                           f"/Filter /{name} /DecodeParms << /Predictor 2 {columns} >>"))
                img(stream(pack(png)[:-20], 10, 6, bpc, cs,
                           f"/Filter /{name} /DecodeParms << /Predictor 15 {columns} >>"))
    data = pattern(rows(10, 1, 8, 6), 25)
    packed = zlib.compress(data)
    for more in (
        "/Filter [ /FlateDecode ]",
        "/Filter [ /ASCIIHexDecode /FlateDecode ]",
        "/Filter [ /FlateDecode /FlateDecode ]",
        "/Filter [ /FlateDecode /ASCIIHexDecode ]",
        "/Filter [ /FlateDecode /Crypt ]",
        "/Filter /Nothing", "/Filter 5", "/Filter [ 5 ]", "/Filter [ ]",
        "/Filter /Fl", "/Filter /JPXDecode", "/Filter /JBIG2Decode",
        "/Filter /DCTDecode", "/Filter /CCITTFaxDecode", "/Filter /RunLengthDecode",
        "/Filter /FlateDecode /DecodeParms << /Predictor 15 /Columns 3 >>",
        "/Filter /FlateDecode /DecodeParms << /Predictor 15 /Columns -1 >>",
        "/Filter /FlateDecode /DecodeParms << /Predictor 2 /Colors 100 >>",
        "/Filter /FlateDecode /DecodeParms << /Predictor 99 >>",
        "/Filter /FlateDecode /DecodeParms [ null ]",
    ):
        for d in (packed, packed.hex().encode() + b">", zlib.compress(packed)):
            img(stream(d, 10, 6, 8, "/DeviceGray", more))
    img(stream(packed[:20], 10, 6, 8, "/DeviceGray", "/Filter /FlateDecode"))
    img(stream(packed[:9] + b"\xff\xff" + packed[11:], 10, 6, 8, "/DeviceGray",
               "/Filter /FlateDecode"))

    section("CCITT")
    for kind, k in (("group3", 0), ("group4", -1)):
        data = fax(37, 12, kind)
        for more in ("/Columns 37", "/Columns 37 /Rows 12", "/Columns 37 /Rows 5",
                     "/Columns 37 /BlackIs1 true", "/Columns 40", "/Columns 20",
                     "", "/Columns 37 /EndOfLine true",
                     "/Columns 37 /EncodedByteAlign true",
                     "/Columns 0 /Rows 0", "/Columns 70000 /Rows 70000"):
            parms = f"/Filter /CCITTFaxDecode /DecodeParms << /K {k} {more} >>"
            img(stream(data, 37, 12, 1, "/DeviceGray", parms))
            img(stream(data, 37, 12, 1, None, "/ImageMask true " + parms))
        parms = f"/Filter /CCITTFaxDecode /DecodeParms << /K {k} /Columns 37 >>"
        img(stream(data, 37, 12, 8, "/DeviceGray", parms))
        img(stream(data, 37, 12, None, "/DeviceGray", parms))
        img(stream(data, 37, 12, 1, "/DeviceRGB", parms))
        img(stream(data, 37, 12, None, None, parms))
        img(stream(data[:20], 37, 12, 1, "/DeviceGray", parms))
        img(stream(data, 30, 20, 1, "/DeviceGray", parms))
        img(stream(data, 37, 12, 1, f"[ /Indexed /DeviceRGB 1 {PAL2} ]", parms))

    section("JPEG")
    files = {
        "L": jpeg("L", 33, 17),
        "RGB": jpeg("RGB", 33, 17),
        "CMYK": jpeg("CMYK", 33, 17),
    }
    for data in files.values():
        for cs in ("/DeviceGray", "/DeviceRGB", "/DeviceCMYK", None, ICC3, LAB,
                   SEP, DEVN, f"[ /Indexed /DeviceRGB 15 {PAL16} ]"):
            img(stream(data, 33, 17, 8, cs, "/Filter /DCTDecode"))
        img(stream(data, 33, 17, 8, "/DeviceRGB",
                   "/Filter /DCTDecode " + decode(3, 1, 0)))
        img(stream(data, 33, 17, 8, "/DeviceCMYK",
                   "/Filter /DCTDecode " + decode(4, 1, 0)))
        img(stream(data, 33, 17, 8, "/DeviceRGB",
                   "/Filter /DCTDecode " + key(3, 0, 90)))
        for w, h in ((33, 10), (33, 30), (20, 17), (40, 17), (66, 34), (1, 1)):
            for cs in ("/DeviceGray", "/DeviceRGB"):
                img(stream(data, w, h, 8, cs, "/Filter /DCTDecode"))
        for bpc in (None, 1, 4, 16):
            img(stream(data, 33, 17, bpc, "/DeviceRGB", "/Filter /DCTDecode"))
        for transform in (0, 1):
            img(stream(data, 33, 17, 8, "/DeviceRGB", "/Filter /DCTDecode "
                       f"/DecodeParms << /ColorTransform {transform} >>"))
        img(stream(data, 33, 17, 8, "/DeviceRGB",
                   "/Filter /DCTDecode /ImageMask true"))
        img(stream(b"junk" + data, 33, 17, 8, "/DeviceRGB", "/Filter /DCTDecode"))
        img(stream(data[:200], 33, 17, 8, "/DeviceRGB", "/Filter /DCTDecode"))
        img(stream(jpeg_size(data, 33, 1), 33, 17, 8, "/DeviceRGB",
                   "/Filter /DCTDecode"))
        img(stream(jpeg_size(data, 33, 0), 33, 17, 8, "/DeviceRGB",
                   "/Filter /DCTDecode"))
        img(stream(zlib.compress(data), 33, 17, 8, "/DeviceRGB",
                   "/Filter [ /FlateDecode /DCTDecode ]"))
    for mode, cs in (("L", "/DeviceGray"), ("RGB", "/DeviceRGB")):
        for size in (64, 60):
            data = jpeg(mode, size, size)
            for drawn in ("32 32", "31 31", "20 60", "16 16", "8 8", "1 1", "0 5",
                          "-3 -3", "64 64"):
                img(stream(data, size, size, 8, cs, "/Filter /DCTDecode"),
                    options=drawn + " 0 0")

    section("JBIG2")
    for name, w, h in (("bug_1087", 16, 16), ("bug_1236", 32, 32),
                       ("bug_631912", 40, 40), ("bug_867501", 20, 20),
                       ("composite-and-xnor", 100, 100),
                       ("composite-or-xor-replace", 100, 100)):
        data = jb2(name + ".jb2")
        parms = "/Filter /JBIG2Decode"
        if os.path.exists(os.path.join(JBIG2, name + ".globals.jb2")):
            parms += (" /DecodeParms << /JBIG2Globals stream "
                      f"{hx(jb2(name + '.globals.jb2'))} << >> >>")
        img(stream(data, w, h, 1, "/DeviceGray", parms))
        img(stream(data, w, h, 1, None, "/ImageMask true " + parms))
        img(stream(data, w, h, 8, "/DeviceGray", parms))
        img(stream(data, w, h, None, None, parms))
        img(stream(data, w, h, 1, f"[ /Indexed /DeviceRGB 1 {PAL2} ]", parms))
        img(stream(data, w, h, 1, "/DeviceGray", "/Filter /JBIG2Decode"))
        img(stream(data, w, h, 1, "/DeviceGray", parms + " /SMask " + masks[0]))
        img(stream(data, w, h, 1, "/DeviceGray", parms + " /SMask " + masks[8]))
        img(stream(base, 6, 4, 8, "/DeviceRGB",
                   "/SMask " + stream(data, w, h, 1, "/DeviceGray", parms)))
        img(stream(base, 6, 4, 8, "/DeviceRGB",
                   "/Mask " + stream(data[:30], w, h, 1, None,
                                     "/ImageMask true " + parms)))
        img(stream(data[:30], w, h, 1, "/DeviceGray", parms))


def at_random(count, seed):
    r = random.Random(seed)
    jpegs = [jpeg(m, w, h, **o) for m in ("L", "RGB", "CMYK")
             for w, h in ((9, 7), (24, 16), (33, 20)) for o in ({},)]
    jb = [(jb2(n + ".jb2"), g) for n, g in (
        ("bug_1236", "bug_1236.globals.jb2"), ("bug_631912", "bug_631912.globals.jb2"),
        ("bug_867501", None), ("composite-and-xnor", None), ("bug_674771", None))]
    faxes = [(fax(w, 9, k), w, n) for w in (17, 32, 37)
             for k, n in (("group3", 0), ("group4", -1))]
    spaces = [cs for cs, _ in SPACES.values()]

    def damage(data):
        data = bytearray(data)
        for _ in range(r.choice((0, 0, 0, 1, 3))):
            if data:
                data[r.randrange(len(data))] = r.randrange(256)
        if r.random() < 0.15:
            del data[r.randrange(len(data) + 1):]
        return bytes(data)

    def one(depth):
        cs, comps = r.choice(list(SPACES.values()))
        bpc = r.choice((1, 2, 4, 8, 8, 8, 16))
        w, h = r.choice((1, 3, 8, 9, 17, 32, 33)), r.choice((1, 2, 7, 16))
        filt = r.choice(("raw", "raw", "flate", "flate", "lzw", "rl", "dct", "dct",
                         "fax", "jb2"))
        line = rows(w, comps, bpc, 1)
        data = pattern(line * h, r.randrange(1, 9999))
        more, parms = [], []
        if filt in ("flate", "lzw"):
            if r.random() < 0.6:
                predictor = r.choice((2, 10, 12, 15, 15))
                if predictor >= 10:
                    data = png_predict(data, line, max(1, comps * bpc // 8))
                parms += [f"/Predictor {predictor}", f"/Columns {w}",
                          f"/Colors {comps}", f"/BitsPerComponent {bpc}"]
            data = zlib.compress(data) if filt == "flate" else lzw(data)
            more.append("/Filter /" + ("FlateDecode" if filt == "flate" else "LZWDecode"))
        elif filt == "rl":
            data = r.choice((runlength, runlength_runs))(data)
            more.append("/Filter /RunLengthDecode")
        elif filt == "dct":
            data = r.choice(jpegs)
            w, h = r.choice(((9, 7), (24, 16), (33, 20)))
            bpc = 8
            if r.random() < 0.6:
                cs, comps = r.choice((SPACES["rgb"], SPACES["gray"], SPACES["cmyk"]))
            if r.random() < 0.2:
                parms.append(f"/ColorTransform {r.randrange(2)}")
            more.append("/Filter /DCTDecode")
        elif filt == "fax":
            data, w, k = r.choice(faxes)
            h, bpc = 9, 1
            parms += [f"/K {k}", f"/Columns {w}"]
            if r.random() < 0.3:
                parms.append(r.choice(("/BlackIs1 true", "/EncodedByteAlign true",
                                       "/EndOfLine true", "/Rows 5")))
            more.append("/Filter /CCITTFaxDecode")
        elif filt == "jb2":
            data, g = r.choice(jb)
            w, h, bpc = r.choice((20, 32, 99)), r.choice((20, 32, 99)), 1
            if g:
                parms.append(f"/JBIG2Globals stream {hx(jb2(g))} << >>")
            more.append("/Filter /JBIG2Decode")
        # JPEG data is only cut or left whole: what is done with damaged
        # entropy coded data is a matter of the JPEG library.
        if filt != "dct":
            data = damage(data)
        if r.random() < 0.1:
            w = max(0, w + r.choice((-1, 1, 7, 100)))
        if r.random() < 0.1:
            h = max(0, h + r.choice((-1, 1, 7, 100)))
        if r.random() < 0.08:
            cs, comps = r.choice(list(SPACES.values()))
        if r.random() < 0.05:
            bpc = r.choice((None, 0, 1, 2, 3, 4, 8, 16))
        top = 2 ** (bpc or 8) - 1
        if r.random() < 0.25:
            pairs = [r.choice(("1 0", "0 1", "0.2 0.7", "-1 2", f"0 {top}",
                               f"{top} 0")) for _ in range(comps)]
            more.append("/Decode [ " + " ".join(pairs) + " ]")
        if r.random() < 0.12:
            more.append("/ImageMask true")
        if parms:
            more.append("/DecodeParms << " + " ".join(parms) + " >>")
        roll = r.random()
        if roll < 0.2:
            pairs = " ".join(f"{r.randint(0, top)} {r.randint(0, top)}"
                             for _ in range(comps))
            more.append(f"/Mask [ {pairs} ]")
        elif roll < 0.45 and depth == 0:
            more.append(r.choice(("/SMask ", "/Mask ")) + one(1))
        if depth == 1 and r.random() < 0.3:
            n = r.choice((1, 3, 3, 4))
            more.append("/Matte [ " + " ".join(f"{r.random():.2f}" for _ in range(n)) + " ]")
        if r.random() < 0.03:
            cs = None
        return stream(data, w, h, bpc, cs, " ".join(more))

    for _ in range(count):
        size = r.choice(("0 0", "0 0", "4 4", "9 9", "16 12"))
        img(one(0), options=f"{size} {r.choice((0, 1, 2, 3))} {r.randrange(2)}")


if len(sys.argv) > 1 and sys.argv[1] == "--random":
    at_random(int(sys.argv[2]), int(sys.argv[3]))
    print("\n".join(out))
else:
    fixed()
    print(HEADER + "\n".join(out))
