#!/usr/bin/env python3
# Copyright 2014 The PDFium Authors
# Use of this source code is governed by a BSD-style license that can be
# found in the LICENSE file.
"""Regenerates the Unicode and code page data of crates/fxcrt from a PDFium
checkout.

    python3 tools/gen_unicode.py /path/to/pdfium                 # write the Rust tables
    python3 tools/gen_unicode.py /path/to/pdfium --cxx           # and the C++ reference
    python3 tools/gen_unicode.py /path/to/pdfium [--cxx] --check # compare, write nothing

Reads

    core/fxcrt/fx_ucddata.inc   the 65536 CHARPROP____ lines
    core/fxcrt/fx_unicode.h     the values of BidiClass, BreakProperty, CharType
    core/fxcrt/fx_unicode.cpp   the bit layout and kFXTextLayoutBidiMirror
    core/fxcrt/fx_codepage.cpp  the kFX_*Unicodes tables
    core/fxcrt/fx_codepage.h    the values of FX_CodePage

and writes

    crates/fxcrt/src/unicode_data.rs    the property table, compacted
    crates/fxcrt/src/codepage_data.rs   the code page tables

How the property table is stored. PDFium expands fx_ucddata.inc twice, into
kTextLayoutCodeProperties (mirror index and bidi class) and, with XFA, into
kExtendedTextLayoutCodeProperties (character type and break property), 128 KiB
each. Here the mirror index goes into a list of the 366 characters that have
one (MIRRORED and MIRROR_INDEX, beside kFXTextLayoutBidiMirror itself as
BIDI_MIRROR), and the other three properties into one value per character:

    PROPERTY_VALUES   the distinct (bidi class, character type, break
                      property) triples, packed into 15 bits
    PROPERTY_BLOCKS   the distinct runs of 64 characters, as indices into
                      PROPERTY_VALUES
    PROPERTY_INDEX    for each of the 1024 runs of 64 characters of the Basic
                      Multilingual Plane, its number in PROPERTY_BLOCKS

The script expands what it wrote again and compares it with what it read,
entry by entry, before it writes anything. unicode_data.rs also carries the
number of entries and the checksums of the two tables as PDFium has them; the
Rust test `table_matches_generator_checksums` rebuilds both tables from the
compact one and compares.

With --cxx a program is compiled from PDFium's own fx_unicode.cpp and
fx_codepage.cpp (a C++20 compiler with a 32 bit wchar_t is needed, `$CXX` or
`c++`) which prints sizes and checksums of the tables as the compiler laid
them out and of the functions over the domains described at `MAIN`, into
crates/fxcrt/data/unicode_cxx_reference.txt. The Rust tests
`matches_cxx_reference` of the modules `unicode` and `codepage` compute the
same lines with the port. The script also compares the table lines with what
it read itself.
"""

import os
import re
import sys
import tempfile

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from pdfium_tables import (fail, fnv1a64, initializer_after, numbers, read,  # noqa: E402
                           strip_comments, words_le, write_if_changed)

PROPERTY_COUNT = 0x10000
BLOCK_BITS = 6
BLOCK_SIZE = 1 << BLOCK_BITS

# The layout of a PROPERTY_VALUES entry; crates/fxcrt/src/unicode.rs has the
# same numbers.
BIDI_CLASS_BITS = 5
CHAR_TYPE_BITS = 4
BREAK_PROPERTY_BITS = 6
CHAR_TYPE_SHIFT = BIDI_CLASS_BITS
BREAK_PROPERTY_SHIFT = BIDI_CLASS_BITS + CHAR_TYPE_BITS

# The layout of PDFium's two tables, which fx_unicode.cpp must still have.
LAYOUT = {
    "kBidiClassBitPos": 0,
    "kBidiClassBitCount": 5,
    "kMirrorBitPos": 5,
    "kMirrorBitCount": 9,
    "kBreakTypeBitPos": 0,
    "kBreakTypeBitCount": 6,
    "kCharTypeBitPos": 6,
    "kCharTypeBitCount": 4,
}
MIRROR_MAX = (1 << LAYOUT["kMirrorBitCount"]) - 1

CHARPROP = re.compile(
    r"  CHARPROP____\(0x([0-9a-f]+)u, (k\w+), (k\w+), (k\w+)\)  // U\+([0-9A-F]{4})")
ENUM = r"enum\s+class\s+%s\s*:\s*uint(8|16|32)_t\s*\{"
LAYOUT_CONSTANT = re.compile(r"constexpr\s+uint16_t\s+(k\w+Bit(?:Pos|Count))\s*=\s*(\d+)\s*;")
MIRROR_TABLE = re.compile(
    r"constexpr\s+auto\s+kFXTextLayoutBidiMirror\s*=\s*std::to_array\s*<\s*uint16_t\s*>\s*\(\s*\{")
CODE_PAGE_TABLE = re.compile(r"const\s+uint16_t\s+(kFX_\w+Unicodes)\s*\[\s*128\s*\]\s*=\s*\{")
CHARSET_UNICODES = re.compile(
    r"const\s+std::array\s*<\s*FX_CharsetUnicodes\s*,\s*(\d+)\s*>\s*kFX_CharsetUnicodes\s*=\s*\{")
CHARSET_UNICODES_ENTRY = re.compile(r"\{\s*FX_Charset::(k\w+)\s*,\s*(kFX_\w+Unicodes)\s*\}")


def enum_values(text, name, path):
    """Name to value of an `enum class`, in the order of the source."""
    m = re.search(ENUM % name, text)
    if not m:
        fail("%s: enum %s not found" % (path, name))
    body = initializer_after(text, m, name)
    values = {}
    following = 0
    for item in body.split(","):
        item = item.strip()
        if not item:
            continue
        m = re.fullmatch(r"(k\w+)(?:\s*=\s*(.+))?", item, flags=re.S)
        if not m:
            fail("%s: enumerator %r of %s not understood" % (path, item, name))
        key, expr = m.group(1), m.group(2)
        if expr is None:
            value = following
        elif re.fullmatch(r"\d+", expr):
            value = int(expr)
        elif re.fullmatch(r"1\s*<<\s*\d+", expr):
            value = 1 << int(expr.split("<<")[1])
        elif expr in values:
            value = values[expr]
        else:
            fail("%s: value %r of %s::%s not understood" % (path, expr, name, key))
        if key in values:
            fail("%s: %s::%s twice" % (path, name, key))
        values[key] = value
        following = value + 1
    return values


def read_properties(pdfium):
    """The entries of fx_ucddata.inc as (mirror index, char type, bidi class,
    break property), all numbers, and the mirror table."""
    header_path = os.path.join(pdfium, "core", "fxcrt", "fx_unicode.h")
    header = strip_comments(read(header_path))
    bidi_classes = enum_values(header, "BidiClass", header_path)
    break_properties = enum_values(header, "BreakProperty", header_path)
    char_types = enum_values(header, "CharType", header_path)
    for name, values, bits in (("BidiClass", bidi_classes, BIDI_CLASS_BITS),
                               ("BreakProperty", break_properties, BREAK_PROPERTY_BITS),
                               ("CharType", char_types, CHAR_TYPE_BITS)):
        if max(values.values()) >= 1 << bits:
            fail("%s no longer fits %d bits" % (name, bits))

    source_path = os.path.join(pdfium, "core", "fxcrt", "fx_unicode.cpp")
    source = strip_comments(read(source_path))
    layout = {name: int(value) for name, value in LAYOUT_CONSTANT.findall(source)}
    if layout != LAYOUT:
        fail("%s: the bit layout changed: %r" % (source_path, layout))
    m = MIRROR_TABLE.search(source)
    if not m:
        fail("%s: kFXTextLayoutBidiMirror not found" % source_path)
    mirror = numbers(initializer_after(source, m, "kFXTextLayoutBidiMirror"),
                     "kFXTextLayoutBidiMirror")
    for value in mirror:
        if not 0 <= value <= 0xFFFF or 0xD800 <= value <= 0xDFFF:
            fail("kFXTextLayoutBidiMirror: %#x is not a character of the BMP" % value)

    data_path = os.path.join(pdfium, "core", "fxcrt", "fx_ucddata.inc")
    entries = []
    for number, line in enumerate(read(data_path).split("\n")):
        if number == PROPERTY_COUNT and line == "":
            break
        m = CHARPROP.fullmatch(line)
        if not m:
            fail("%s:%d: line not understood: %r" % (data_path, number + 1, line))
        if int(m.group(5), 16) != number:
            fail("%s:%d: out of order" % (data_path, number + 1))
        index = int(m.group(1), 16)
        if index != MIRROR_MAX and index >= len(mirror):
            fail("%s:%d: bad mirror index" % (data_path, number + 1))
        try:
            entries.append((index, char_types[m.group(2)], bidi_classes[m.group(3)],
                            break_properties[m.group(4)]))
        except KeyError as e:
            fail("%s:%d: unknown name %s" % (data_path, number + 1, e))
    if len(entries) != PROPERTY_COUNT:
        fail("%s: %d entries" % (data_path, len(entries)))
    return entries, mirror


def text_layout(entries):
    """kTextLayoutCodeProperties"""
    return [(index << LAYOUT["kMirrorBitPos"]) | (bidi << LAYOUT["kBidiClassBitPos"])
            for index, _, bidi, _ in entries]


def extended_text_layout(entries):
    """kExtendedTextLayoutCodeProperties"""
    return [(char_type << LAYOUT["kCharTypeBitPos"]) | (brk << LAYOUT["kBreakTypeBitPos"])
            for _, char_type, _, brk in entries]


def compact(entries):
    packed = [bidi | (char_type << CHAR_TYPE_SHIFT) | (brk << BREAK_PROPERTY_SHIFT)
              for _, char_type, bidi, brk in entries]
    values = sorted(set(packed))
    if len(values) > 256:
        fail("more than 256 distinct property values")
    number = {value: i for i, value in enumerate(values)}
    blocks = []
    block_number = {}
    index = []
    for start in range(0, PROPERTY_COUNT, BLOCK_SIZE):
        block = tuple(number[v] for v in packed[start:start + BLOCK_SIZE])
        if block not in block_number:
            block_number[block] = len(blocks)
            blocks.append(block)
        index.append(block_number[block])
    if len(blocks) > 256:
        fail("more than 256 distinct blocks")
    mirrored = [(code, entry[0]) for code, entry in enumerate(entries) if entry[0] != MIRROR_MAX]

    # What the Rust lookup does, for every character.
    mirror_of = dict(mirrored)
    for code, (mirror_index, char_type, bidi, brk) in enumerate(entries):
        value = values[blocks[index[code >> BLOCK_BITS]][code & (BLOCK_SIZE - 1)]]
        got = (mirror_of.get(code, MIRROR_MAX),
               (value >> CHAR_TYPE_SHIFT) & ((1 << CHAR_TYPE_BITS) - 1),
               value & ((1 << BIDI_CLASS_BITS) - 1),
               value >> BREAK_PROPERTY_SHIFT)
        if got != (mirror_index, char_type, bidi, brk):
            fail("the compact table is wrong at U+%04X" % code)
    return values, [v for block in blocks for v in block], index, mirrored


def rust_array(name, doc, kind, items, cfg_test=False):
    """A static in the layout rustfmt gives a long array of short items."""
    out = ["/// " + line for line in doc.split("\n")]
    if cfg_test:
        out.append("#[cfg(test)]")
    out.append("pub(crate) static %s: [%s; %d] = [" % (name, kind, len(items)))
    line = "   "
    for item in items:
        item = " %s," % item
        if len(line) + len(item) > 99:
            out.append(line)
            line = "   "
        line += item
    out.append(line)
    out.append("];")
    return "\n".join(out) + "\n"


def unicode_data(entries, mirror):
    values, blocks, index, mirrored = compact(entries)
    parts = ["""\
// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Generated by tools/gen_unicode.py from PDFium: core/fxcrt/fx_ucddata.inc,
// fx_unicode.cpp. Do not edit.

//! The character properties of `fx_ucddata.inc`, compacted. The layout is
//! described in `tools/gen_unicode.py` and read by `unicode.rs`.

/// The number of entries of `kTextLayoutCodeProperties` and of
/// `kExtendedTextLayoutCodeProperties`.
pub(crate) const PROPERTY_COUNT: usize = %d;

/// FNV-1a (64 bit) of `kTextLayoutCodeProperties`, its values little-endian.
#[cfg(test)]
pub(crate) const TEXT_LAYOUT_CHECKSUM: u64 = 0x%016x;

/// FNV-1a (64 bit) of `kExtendedTextLayoutCodeProperties`, its values
/// little-endian.
#[cfg(test)]
pub(crate) const EXTENDED_TEXT_LAYOUT_CHECKSUM: u64 = 0x%016x;

/// FNV-1a (64 bit) of `kFXTextLayoutBidiMirror`, its values little-endian.
#[cfg(test)]
pub(crate) const BIDI_MIRROR_CHECKSUM: u64 = 0x%016x;

/// The characters in a block of `PROPERTY_BLOCKS`, as a power of two.
pub(crate) const BLOCK_BITS: u32 = %d;
""" % (PROPERTY_COUNT, fnv1a64(words_le(text_layout(entries))),
       fnv1a64(words_le(extended_text_layout(entries))), fnv1a64(words_le(mirror)), BLOCK_BITS)]
    parts.append(rust_array(
        "PROPERTY_VALUES",
        "The distinct properties: bidi class in bits 0 to 4, character type in\n"
        "bits 5 to 8, break property in bits 9 to 14.",
        "u16", ["0x%04X" % v for v in values]))
    parts.append(rust_array(
        "PROPERTY_BLOCKS",
        "The distinct blocks of %d characters, one after the other: indices into\n"
        "`PROPERTY_VALUES`." % BLOCK_SIZE,
        "u8", ["%d" % v for v in blocks]))
    parts.append(rust_array(
        "PROPERTY_INDEX",
        "For each block of %d characters of the Basic Multilingual Plane, its\n"
        "number in `PROPERTY_BLOCKS`." % BLOCK_SIZE,
        "u8", ["%d" % v for v in index]))
    parts.append(rust_array(
        "MIRRORED",
        "The characters that have a mirror character, in ascending order.",
        "u16", ["0x%04X" % code for code, _ in mirrored]))
    parts.append(rust_array(
        "MIRROR_INDEX",
        "For each character of `MIRRORED`, the index of its mirror character in\n"
        "`BIDI_MIRROR`: the mirror field of `kTextLayoutCodeProperties`.",
        "u16", ["%d" % index for _, index in mirrored]))
    parts.append(rust_array("BIDI_MIRROR", "`kFXTextLayoutBidiMirror`", "u16",
                            ["0x%04X" % v for v in mirror]))
    return "\n".join(parts)


def rust_name(symbol):
    """kFX_MSWinEasternEuropeanUnicodes -> MSWIN_EASTERN_EUROPEAN_UNICODES"""
    name = symbol[len("kFX_"):]
    name = re.sub(r"(?<=[a-z])(?=[A-Z])", "_", name)
    name = name.replace("MSDOS", "MSDOS_").replace("MSWin", "MSWIN")
    return re.sub(r"_+", "_", name).upper()


def read_code_pages(pdfium):
    """The kFX_*Unicodes tables in the order of kFX_CharsetUnicodes, as
    (charset name, table name, values)."""
    path = os.path.join(pdfium, "core", "fxcrt", "fx_codepage.cpp")
    text = strip_comments(read(path))
    tables = {}
    for m in CODE_PAGE_TABLE.finditer(text):
        values = numbers(initializer_after(text, m, m.group(1)), m.group(1))
        if len(values) != 128:
            fail("%s: %d values" % (m.group(1), len(values)))
        words_le(values)
        tables[m.group(1)] = values
    m = CHARSET_UNICODES.search(text)
    if not m:
        fail("%s: kFX_CharsetUnicodes not found" % path)
    # The initializer is doubly braced.
    body = initializer_after(text, m, "kFX_CharsetUnicodes")
    order = CHARSET_UNICODES_ENTRY.findall(body)
    if re.sub(r"[{},\s]", "", CHARSET_UNICODES_ENTRY.sub("", body)):
        fail("%s: kFX_CharsetUnicodes not understood" % path)
    if len(order) != int(m.group(1)) or sorted(t for _, t in order) != sorted(tables):
        fail("%s: kFX_CharsetUnicodes does not name every table once" % path)
    return [(charset, table, tables[table]) for charset, table in order]


def codepage_data(code_pages):
    parts = ["""\
// Copyright 2018 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Generated by tools/gen_unicode.py from PDFium: core/fxcrt/fx_codepage.cpp.
// Do not edit.

//! The Unicode characters of the bytes 0x80 to 0xFF of eight code pages, in
//! the order of `kFX_CharsetUnicodes`.
"""]
    for charset, table, values in code_pages:
        parts.append(rust_array(rust_name(table), "`%s`, of `FX_Charset::%s`" % (table, charset),
                                "u16", ["0x%04X" % v for v in values]))
    return "\n".join(parts)


# What the C++ prints. `Fnv` is FNV-1a (64 bit), over the bytes named.
#
#   table <name> <entries> <checksum of the values, little-endian>
#       the three tables of fx_unicode.cpp
#   function <name> <characters> <checksum>
#       GetBidiClass, GetCharType, GetBreakProperty (one byte a character, the
#       value of the enumerator) and GetMirrorChar (four bytes, little-endian)
#       over every Unicode scalar value, U+0000 to U+10FFFF without the
#       surrogates, in ascending order
#   charset_unicodes <index> <charset> <entries> <checksum, as for a table>
#       kFX_CharsetUnicodes
#   charset <value> <code page> <flag> <is CJK>
#       for every value that FX_GetCharsetFromInt() returns unchanged:
#       FX_GetCodePageFromCharset, FX_CharsetFlagForCharset, FX_CharSetIsCJK
#   codepage <value> <charset>
#       for every enumerator of FX_CodePage: FX_GetCharsetFromCodePage
#   charset_from_int <first> <last> <checksum>
#       FX_GetCharsetFromInt over the range, one byte a value
#   code_page_from_charset 0 255 <checksum>
#       FX_GetCodePageFromCharset over every uint8_t, two bytes little-endian
#   charset_from_code_page 0 65535 <checksum>
#       FX_GetCharsetFromCodePage over every uint16_t, one byte a value
#   acp <value>
#       FX_GetACP
#   wide_char_to_multi_byte <buffer size> <result> <the buffer, in hex>
#   multi_byte_to_wide_char <buffer size> <result> <the buffer, in hex>
#       FX_WideCharToMultiByte and FX_MultiByteToWideChar with kDefANSI over
#       kWide and kNarrow below, into buffers of three sizes that were filled
#       with 0xAA and U+FFFD
MAIN = r"""
static_assert(sizeof(wchar_t) == 4, "a 32 bit wchar_t is needed");

template <typename T>
uint64_t WordsChecksum(const T& table) {
  check::Fnv fnv;
  for (uint16_t v : table) {
    fnv.Word(v);
  }
  return fnv.h;
}

template <typename F>
void Function(const char* name, bool wide, F f) {
  check::Fnv fnv;
  unsigned count = 0;
  for (uint32_t c = 0; c <= 0x10ffff; ++c) {
    if (c >= 0xd800 && c <= 0xdfff) {
      continue;
    }
    uint32_t v = static_cast<uint32_t>(f(static_cast<wchar_t>(c)));
    if (wide) {
      fnv.DWord(v);
    } else {
      fnv.Byte(static_cast<uint8_t>(v));
    }
    ++count;
  }
  printf("function %s %u %016llx\n", name, count, static_cast<unsigned long long>(fnv.h));
}

int main() {
  printf("table kTextLayoutCodeProperties %zu %016llx\n", kTextLayoutCodeProperties.size(),
         static_cast<unsigned long long>(WordsChecksum(kTextLayoutCodeProperties)));
  printf("table kExtendedTextLayoutCodeProperties %zu %016llx\n",
         kExtendedTextLayoutCodeProperties.size(),
         static_cast<unsigned long long>(WordsChecksum(kExtendedTextLayoutCodeProperties)));
  printf("table kFXTextLayoutBidiMirror %zu %016llx\n", kFXTextLayoutBidiMirror.size(),
         static_cast<unsigned long long>(WordsChecksum(kFXTextLayoutBidiMirror)));
  Function("GetBidiClass", false, [](wchar_t c) { return pdfium::unicode::GetBidiClass(c); });
  Function("GetMirrorChar", true, [](wchar_t c) { return pdfium::unicode::GetMirrorChar(c); });
  Function("GetCharType", false, [](wchar_t c) { return pdfium::unicode::GetCharType(c); });
  Function("GetBreakProperty", false,
           [](wchar_t c) { return pdfium::unicode::GetBreakProperty(c); });

  for (size_t i = 0; i < kFX_CharsetUnicodes.size(); ++i) {
    printf("charset_unicodes %zu %d %zu %016llx\n", i,
           static_cast<int>(kFX_CharsetUnicodes[i].charset_),
           kFX_CharsetUnicodes[i].unicodes_.size(),
           static_cast<unsigned long long>(WordsChecksum(kFX_CharsetUnicodes[i].unicodes_)));
  }
  for (int v = 0; v <= 255; ++v) {
    FX_Charset charset = FX_GetCharsetFromInt(v);
    if (static_cast<int>(charset) != v) {
      continue;
    }
    printf("charset %d %d %u %d\n", v, static_cast<int>(FX_GetCodePageFromCharset(charset)),
           static_cast<unsigned>(FX_CharsetFlagForCharset(charset)),
           FX_CharSetIsCJK(charset) ? 1 : 0);
  }
  static const int kCodePages[] = {@CODE_PAGES@};
  for (int v : kCodePages) {
    printf("codepage %d %d\n", v,
           static_cast<int>(FX_GetCharsetFromCodePage(static_cast<FX_CodePage>(v))));
  }
  {
    check::Fnv fnv;
    for (int v = -1000; v <= 1000; ++v) {
      fnv.Byte(static_cast<uint8_t>(FX_GetCharsetFromInt(v)));
    }
    printf("charset_from_int -1000 1000 %016llx\n", static_cast<unsigned long long>(fnv.h));
  }
  {
    check::Fnv fnv;
    for (int v = 0; v <= 255; ++v) {
      fnv.Word(static_cast<uint16_t>(FX_GetCodePageFromCharset(static_cast<FX_Charset>(v))));
    }
    printf("code_page_from_charset 0 255 %016llx\n", static_cast<unsigned long long>(fnv.h));
  }
  {
    check::Fnv fnv;
    for (int v = 0; v <= 65535; ++v) {
      fnv.Byte(static_cast<uint8_t>(FX_GetCharsetFromCodePage(static_cast<FX_CodePage>(v))));
    }
    printf("charset_from_code_page 0 65535 %016llx\n", static_cast<unsigned long long>(fnv.h));
  }
  printf("acp %d\n", static_cast<int>(FX_GetACP()));

  static const wchar_t kWide[] = {0x54,   0xe9, 0x100, 0xff,
                                  0x4e2d, 0x7f, 0x80,  0x1f3a8, 0x0, 0x41};
  static const char kNarrow[] = {0x54, 0x65, 0x00, 0x7f, char(0x80), char(0xe9), char(0xff)};
  for (size_t size : {size_t{0}, size_t{3}, size_t{16}}) {
    std::vector<char> buf(size, char(0xaa));
    size_t result = FX_WideCharToMultiByte(FX_CodePage::kDefANSI,
                                           WideStringView(kWide, std::size(kWide)), buf);
    printf("wide_char_to_multi_byte %zu %zu ", size, result);
    for (char c : buf) {
      printf("%02x", static_cast<unsigned>(static_cast<uint8_t>(c)));
    }
    printf("\n");
  }
  for (size_t size : {size_t{0}, size_t{3}, size_t{16}}) {
    std::vector<wchar_t> buf(size, wchar_t{0xfffd});
    size_t result = FX_MultiByteToWideChar(
        FX_CodePage::kDefANSI, ByteStringView(kNarrow, std::size(kNarrow)), buf);
    printf("multi_byte_to_wide_char %zu %zu ", size, result);
    for (wchar_t c : buf) {
      printf("%04x", static_cast<unsigned>(c));
    }
    printf("\n");
  }
  return 0;
}
"""


def cxx_source(pdfium):
    path = os.path.join(pdfium, "core", "fxcrt", "fx_codepage.h")
    code_pages = enum_values(strip_comments(read(path)), "FX_CodePage", path)
    from verify_data_cxx import COMMON
    return "\n".join([
        # The tables are in unnamed namespaces, so the sources are included
        # rather than linked. PDF_ENABLE_XFA brings in the second table.
        "#define PDF_ENABLE_XFA 1",
        '#include "core/fxcrt/fx_unicode.cpp"',
        '#include "core/fxcrt/fx_codepage.cpp"',
        "#include <iterator>",
        COMMON,
        MAIN.replace("@CODE_PAGES@", ", ".join("%d" % v for v in code_pages.values())),
    ])


def cxx_reference(pdfium, entries, mirror, code_pages):
    from verify_data_cxx import run
    with tempfile.TemporaryDirectory() as work:
        os.makedirs(os.path.join(work, "build"))
        output = run(pdfium, "unicode", cxx_source(pdfium), work)

    # The tables as the compiler has them against the tables as read here.
    path = os.path.join(pdfium, "core", "fxcrt", "fx_codepage.h")
    charsets = enum_values(strip_comments(read(path)), "FX_Charset", path)
    expected = [
        "table kTextLayoutCodeProperties %d %016x" %
        (len(entries), fnv1a64(words_le(text_layout(entries)))),
        "table kExtendedTextLayoutCodeProperties %d %016x" %
        (len(entries), fnv1a64(words_le(extended_text_layout(entries)))),
        "table kFXTextLayoutBidiMirror %d %016x" % (len(mirror), fnv1a64(words_le(mirror))),
    ] + [
        "charset_unicodes %d %d %d %016x" % (i, charsets[charset], len(values),
                                             fnv1a64(words_le(values)))
        for i, (charset, _, values) in enumerate(code_pages)
    ]
    got = [line for line in output.split("\n")
           if line.startswith("table ") or line.startswith("charset_unicodes ")]
    if got != expected:
        for a, b in zip(got, expected):
            if a != b:
                print("MISMATCH the C++ has %r, the script read %r" % (a, b))
        fail("the tables as compiled differ from the tables as read")
    return ("# Generated by tools/gen_unicode.py --cxx: what PDFium's C++ gives. Do not edit.\n" +
            output)


def main():
    flags = {"--check", "--cxx"}
    args = [a for a in sys.argv[1:] if a not in flags]
    check = "--check" in sys.argv[1:]
    cxx = "--cxx" in sys.argv[1:]
    if len(args) != 1 or args[0].startswith("-"):
        sys.exit(__doc__)
    pdfium = args[0]
    crate = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))),
                         "crates", "fxcrt")

    entries, mirror = read_properties(pdfium)
    code_pages = read_code_pages(pdfium)
    outputs = [
        (os.path.join(crate, "src", "unicode_data.rs"), unicode_data(entries, mirror)),
        (os.path.join(crate, "src", "codepage_data.rs"), codepage_data(code_pages)),
    ]
    if cxx:
        outputs.append((os.path.join(crate, "data", "unicode_cxx_reference.txt"),
                        cxx_reference(pdfium, entries, mirror, code_pages)))

    stale = []
    for path, text in outputs:
        name = os.path.relpath(path, crate)
        if check:
            same = os.path.exists(path) and read(path) == text
            if not same:
                stale.append(name)
            print("%s: %s" % (name, "up to date" if same else "DIFFERS"))
        else:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            print("%s: %s" % (name, "written" if write_if_changed(path, text) else "unchanged"))
    print("%d properties (%d mirrored), %d code page tables%s" %
          (len(entries), sum(1 for e in entries if e[0] != MIRROR_MAX), len(code_pages),
           "; the C++ agrees with the tables as read" if cxx else ""))
    if stale:
        sys.exit(1)


if __name__ == "__main__":
    main()
