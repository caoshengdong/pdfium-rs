#!/usr/bin/env python3
# Copyright 2014 The PDFium Authors
# Use of this source code is governed by a BSD-style license that can be
# found in the LICENSE file.
"""Regenerates the data of crates/fontdata from a PDFium checkout.

    python3 tools/gen_fontdata.py /path/to/pdfium

Reads the byte arrays of core/fxge/fontdata/chromefontdata, the order in
which core/fxge/cfx_standardfont.cpp hands them out, and the compressed Adobe
glyph list `ft_adobe_glyph_list` of third_party/freetype/include/pstables.h,
and writes

    crates/fontdata/data/fonts/<name>.cff|.pfb    the font files, byte for byte
    crates/fontdata/data/ft_adobe_glyph_list.bin  the glyph list
    crates/fontdata/data/manifest.txt             lengths, checksums, order

The Rust test `data_matches_manifest` recomputes the lengths and checksums of
the manifest through the crate's accessors. tools/verify_data_cxx.py checks
the same against the arrays as a C++ compiler sees them.
"""

import os
import re
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from pdfium_tables import (fail, fnv1a64, initializer_after, numbers, read,  # noqa: E402
                           size_expr, strip_comments, write_if_changed)

FONT_DECLARATION = re.compile(
    r"extern\s+const\s+std::array\s*<\s*uint8_t\s*,\s*(\d+)\s*>\s*(k\w+FontData)\s*;")
FONT_DEFINITION = re.compile(
    r"const\s+std::array\s*<\s*uint8_t\s*,\s*(\d+)\s*>\s*(k\w+FontData)\s*=\s*\{")
STANDARD_FONTS = re.compile(r"\bkFoxitFonts\s*=\s*\{")
GENERIC_FONT = re.compile(r"\b(kGenericSansFont|kGenericSerifFont)\s*=\s*(k\w+FontData)\s*;")
GLYPH_LIST = re.compile(
    r"const\s+unsigned\s+char\s+ft_adobe_glyph_list\s*\[([^\]]*)\]\s*"
    r"#ifdef\s+DEFINE_PS_TABLES_DATA\s*=\s*\{")


def byte_values(values, what):
    for v in values:
        if not 0 <= v <= 0xFF:
            fail("%s: value %#x does not fit a byte" % (what, v))
    return bytes(values)


def font_kind(data, what):
    """What kind of font file the bytes are, and the name of the font in it."""
    if data[:2] == b"\x80\x01":
        # Printer Font Binary: segments of `0x80 <type> <length, 4 bytes LE>`,
        # ASCII (1) and binary (2), up to the end marker (3).
        at = 0
        kinds = []
        while True:
            if at + 2 > len(data) or data[at] != 0x80:
                fail("%s: broken PFB segment at %d" % (what, at))
            kind = data[at + 1]
            if kind == 3:
                if at + 2 != len(data):
                    fail("%s: bytes after the end of the PFB" % what)
                break
            if kind not in (1, 2):
                fail("%s: unknown PFB segment type %d" % (what, kind))
            kinds.append(kind)
            at += 6 + int.from_bytes(data[at + 2:at + 6], "little")
        if kinds != [1, 2, 1]:
            fail("%s: unexpected PFB segments %r" % (what, kinds))
        m = re.match(rb"%!PS-AdobeFont-1\.0: (\S+) ", data[6:])
        if not m:
            fail("%s: no Type 1 header" % what)
        if b"/BlendAxisTypes" not in data or b"/WeightVector" not in data:
            fail("%s: not a multiple master font" % what)
        return "pfb", m.group(1).decode("ascii")
    if data[:3] == b"\x01\x00\x04":
        # Bare CFF: header (major 1, minor 0, header size 4, offset size),
        # then the Name INDEX: count (2 bytes), offset size, offsets, names.
        count = int.from_bytes(data[4:6], "big")
        off_size = data[6]
        if count != 1 or off_size != 1 or data[7] != 1:
            fail("%s: unexpected CFF Name INDEX" % what)
        name = data[9:9 + data[8] - 1]
        return "cff", name.decode("ascii")
    fail("%s: unknown font format %r" % (what, data[:4]))


def read_fonts(pdfium):
    font_dir = os.path.join(pdfium, "core", "fxge", "fontdata", "chromefontdata")
    declared = {m.group(2): int(m.group(1)) for m in FONT_DECLARATION.finditer(
        strip_comments(read(os.path.join(font_dir, "chromefontdata.h"))))}
    fonts = {}
    for name in sorted(os.listdir(font_dir)):
        if not name.endswith(".cpp"):
            continue
        text = strip_comments(read(os.path.join(font_dir, name)))
        matches = list(FONT_DEFINITION.finditer(text))
        if len(matches) != 1:
            fail("%s: expected one font array" % name)
        symbol = matches[0].group(2)
        data = byte_values(numbers(initializer_after(text, matches[0], symbol), symbol), symbol)
        if len(data) != int(matches[0].group(1)):
            fail("%s: %d bytes, but the array is declared with %s" %
                 (symbol, len(data), matches[0].group(1)))
        if declared.get(symbol) != len(data):
            fail("%s: chromefontdata.h declares another size" % symbol)
        kind, ps_name = font_kind(data, symbol)
        fonts[symbol] = {
            "symbol": symbol,
            "data": data,
            "kind": kind,
            "ps_name": ps_name,
            "file": "fonts/%s.%s" % (name[:-len(".cpp")], kind),
        }
    if set(fonts) != set(declared):
        fail("chromefontdata.h and the .cpp files do not define the same fonts")

    text = strip_comments(read(os.path.join(pdfium, "core", "fxge", "cfx_standardfont.cpp")))
    matches = list(STANDARD_FONTS.finditer(text))
    if len(matches) != 1:
        fail("cfx_standardfont.cpp: kFoxitFonts not found")
    body = initializer_after(text, matches[0], "kFoxitFonts")
    order = re.findall(r"k\w+FontData", body)
    if re.sub(r"[{},\s]", "", re.sub(r"k\w+FontData", "", body)):
        fail("cfx_standardfont.cpp: kFoxitFonts not understood")
    generic = dict(GENERIC_FONT.findall(text))
    if set(generic) != {"kGenericSansFont", "kGenericSerifFont"}:
        fail("cfx_standardfont.cpp: the generic fonts were not found")
    roles = [(str(i), symbol) for i, symbol in enumerate(order)]
    roles += [("sans", generic["kGenericSansFont"]), ("serif", generic["kGenericSerifFont"])]
    if len(order) != 14 or sorted(s for _, s in roles) != sorted(fonts):
        fail("cfx_standardfont.cpp does not use each font exactly once")
    return [(role, fonts[symbol]) for role, symbol in roles]


def glyph_list_entries(data):
    """Every glyph name of the compressed list with its Unicode value, in the
    order of the table (depth first, children in stored order).

    A node is: the letters of its edge, all but the last with bit 7 set; a
    byte with the number of children in bits 0-6 and bit 7 set if a value
    follows; the value, 2 bytes big-endian, if any; the offsets of the
    children, 2 bytes big-endian each. The root has no letters and no value:
    a zero byte, the number of children, their offsets.
    """
    entries = []

    def node(offset, prefix):
        name = bytearray(prefix)
        while True:
            c = data[offset]
            offset += 1
            name.append(c & 0x7F)
            if not c & 0x80:
                break
        count = data[offset] & 0x7F
        if data[offset] & 0x80:
            entries.append((bytes(name), data[offset + 1] << 8 | data[offset + 2]))
            offset += 3
        else:
            offset += 1
        for i in range(count):
            node(data[offset + 2 * i] << 8 | data[offset + 2 * i + 1], name)

    if data[0] != 0:
        fail("ft_adobe_glyph_list: unexpected root")
    for i in range(data[1]):
        node(data[2 + 2 * i] << 8 | data[3 + 2 * i], b"")
    return entries


def read_glyph_list(pdfium):
    path = os.path.join(pdfium, "third_party", "freetype", "include", "pstables.h")
    text = strip_comments(read(path))
    matches = list(GLYPH_LIST.finditer(text))
    if len(matches) != 1:
        fail("pstables.h: ft_adobe_glyph_list not found")
    body = initializer_after(text, matches[0], "ft_adobe_glyph_list")
    data = byte_values(numbers(body, "ft_adobe_glyph_list"), "ft_adobe_glyph_list")
    if len(data) != size_expr(matches[0].group(1), "ft_adobe_glyph_list"):
        fail("ft_adobe_glyph_list: length differs from the declared one")
    return data


def entries_checksum(entries):
    """Checksum of the names and values: per entry the name, a zero byte and
    the value as 2 bytes little-endian."""
    blob = bytearray()
    for name, value in entries:
        blob += name + b"\0" + value.to_bytes(2, "little")
    return fnv1a64(blob)


def generate(pdfium, crate):
    if not os.path.isdir(os.path.join(pdfium, "core", "fxge")):
        fail("%s is not a PDFium checkout" % pdfium)
    fonts = read_fonts(pdfium)
    glyph_list = read_glyph_list(pdfium)
    entries = glyph_list_entries(glyph_list)

    os.makedirs(os.path.join(crate, "data", "fonts"), exist_ok=True)
    manifest = [
        "# Generated by tools/gen_fontdata.py from PDFium. Do not edit.",
        "# font <index in kFoxitFonts, or sans|serif for the generic fonts> <C++ symbol> <file>"
        " <cff|pfb> <bytes> <FNV-1a 64 of the bytes> <name of the font in the file>",
        "# glyph_list <C++ symbol> <file> <bytes> <FNV-1a 64 of the bytes> <glyph names>"
        " <FNV-1a 64 of the names and their values>",
    ]
    wanted = set()
    total = 0
    for role, font in fonts:
        write_if_changed(os.path.join(crate, "data", font["file"]), font["data"])
        wanted.add(os.path.basename(font["file"]))
        total += len(font["data"])
        manifest.append("font %s %s %s %s %d %016x %s" %
                        (role, font["symbol"], font["file"], font["kind"], len(font["data"]),
                         fnv1a64(font["data"]), font["ps_name"]))
    for stale in sorted(set(os.listdir(os.path.join(crate, "data", "fonts"))) - wanted):
        os.remove(os.path.join(crate, "data", "fonts", stale))
    write_if_changed(os.path.join(crate, "data", "ft_adobe_glyph_list.bin"), glyph_list)
    manifest.append("glyph_list ft_adobe_glyph_list ft_adobe_glyph_list.bin %d %016x %d %016x" %
                    (len(glyph_list), fnv1a64(glyph_list), len(entries),
                     entries_checksum(entries)))
    write_if_changed(os.path.join(crate, "data", "manifest.txt"), "\n".join(manifest) + "\n")
    print("fontdata: %d fonts, %d bytes; glyph list %d bytes, %d names" %
          (len(fonts), total, len(glyph_list), len(entries)))


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    generate(sys.argv[1], os.path.join(root, "crates", "fontdata"))


if __name__ == "__main__":
    main()
