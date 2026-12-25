#!/usr/bin/env python3
# Copyright 2014 The PDFium Authors
# Use of this source code is governed by a BSD-style license that can be
# found in the LICENSE file.
"""Regenerates the data of crates/cmaps from a PDFium checkout.

    python3 tools/gen_cmaps.py /path/to/pdfium

Reads every table of core/fpdfapi/cmaps/{GB1,CNS1,Japan1,Korea1} and writes

    crates/cmaps/data/<set>/<C++ symbol>.bin   the table, 16-bit words, little-endian
    crates/cmaps/data/manifest.txt             per table: number of words and checksum;
                                               per CMap record: its fields
    crates/cmaps/src/tables.rs                 the records and `include_bytes!` of the data

The Rust test `tables_match_manifest` recomputes the counts and checksums of
the manifest through the crate's accessors. tools/verify_data_cxx.py checks
the same against the tables as a C++ compiler sees them.
"""

import os
import re
import sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from pdfium_tables import (fail, fnv1a64, initializer_after, numbers, read,  # noqa: E402
                           size_expr, strip_comments, words_le,
                           write_if_changed)

# Directory, Rust name of the set, the header that declares the tables, the
# file with the CMap records and the file with the CID to Unicode table.
SETS = [
    ("GB1", "Gb1", "cmaps_gb1.h", "cmaps_gb1.inc", "Adobe-GB1-UCS2_5.inc"),
    ("CNS1", "Cns1", "cmaps_cns1.h", "cmaps_cns1.inc", "Adobe-CNS1-UCS2_5.inc"),
    ("Japan1", "Japan1", "cmaps_japan1.h", "cmaps_japan1.inc",
     "Adobe-Japan1-UCS2_4.inc"),
    ("Korea1", "Korea1", "cmaps_korea1.h", "cmaps_korea1.inc",
     "Adobe-Korea1-UCS2_2.inc"),
]

WORD_TABLE = re.compile(r"const\s+uint16_t\s+(k\w+)\s*\[([^\]]*)\]\s*=\s*\{")
DWORD_TABLE = re.compile(r"const\s+DWordCIDMap\s+(k\w+)\s*\[([^\]]*)\]\s*=\s*\{")
CID2UNICODE = re.compile(
    r"inline\s+constexpr\s+uint16_t\s+(k\w+CID2Unicode\w*)\s*\[\s*\]\s*=\s*\{")
CMAP_ARRAY = re.compile(r"inline\s+constexpr\s+CMap\s+(k\w+_cmaps)\s*\[\s*\]\s*=\s*\{")
CMAP_RECORD = re.compile(
    r'\{\s*"([^"]+)"\s*,\s*(k\w+)\s*,\s*(nullptr|k\w+)\s*,\s*(\d+)\s*,\s*(\d+)\s*,'
    r"\s*CMap::Type::(kSingle|kRange)\s*,\s*(-?\d+)\s*,?\s*\}")
EXTERN = re.compile(r"extern\s+const\s+(uint16_t|DWordCIDMap)\s+(k\w+)\s*\[\s*\]\s*;")


class Table:
    def __init__(self, charset, symbol, kind, values):
        self.charset = charset
        self.symbol = symbol
        self.kind = kind  # "word", "dword" or "cid2unicode"
        self.values = values
        self.file = "%s/%s.bin" % (charset, symbol)
        self.checksum = fnv1a64(words_le(values))


def read_set(cmaps_dir, directory, header, records_file, cid2unicode_file):
    """All tables and records of one character collection."""
    set_dir = os.path.join(cmaps_dir, directory)
    tables = {}

    for name in sorted(os.listdir(set_dir)):
        if not name.endswith(".cpp"):
            continue
        text = strip_comments(read(os.path.join(set_dir, name)))
        found = 0
        for regex, kind, width in ((WORD_TABLE, "word", 1), (DWORD_TABLE, "dword", 4)):
            for m in regex.finditer(text):
                symbol = m.group(1)
                values = numbers(initializer_after(text, m, symbol), symbol)
                declared = size_expr(m.group(2), symbol) * width
                if len(values) != declared:
                    fail("%s: %d values, but the array is declared with %d" %
                         (symbol, len(values), declared))
                if symbol in tables:
                    fail("%s is defined twice" % symbol)
                tables[symbol] = Table(directory, symbol, kind, values)
                found += 1
        if found == 0:
            fail("%s defines no table" % name)

    text = strip_comments(read(os.path.join(set_dir, cid2unicode_file)))
    matches = list(CID2UNICODE.finditer(text))
    if len(matches) != 1:
        fail("%s: expected one CID to Unicode table" % cid2unicode_file)
    symbol = matches[0].group(1)
    cid2unicode = Table(directory, symbol, "cid2unicode",
                        numbers(initializer_after(text, matches[0], symbol), symbol))

    # Every table the header declares must have been read, apart from the
    # few that PDFium declares without defining; and nothing may be defined
    # that the header does not declare.
    declared = {m.group(2): m.group(1)
                for m in EXTERN.finditer(strip_comments(read(os.path.join(set_dir, header))))}
    for symbol, table in tables.items():
        if symbol not in declared:
            fail("%s is not declared in %s" % (symbol, header))
        if (declared[symbol] == "DWordCIDMap") != (table.kind == "dword"):
            fail("%s: declared and defined with different types" % symbol)
    undefined = sorted(set(declared) - set(tables))

    text = strip_comments(read(os.path.join(set_dir, records_file)))
    matches = list(CMAP_ARRAY.finditer(text))
    if len(matches) != 1:
        fail("%s: expected one array of CMap records" % records_file)
    array_symbol = matches[0].group(1)
    body = initializer_after(text, matches[0], array_symbol)
    records = []
    for m in CMAP_RECORD.finditer(body):
        name, word, dword, word_count, dword_count, kind, use_offset = m.groups()
        records.append({
            "name": name,
            "word": word,
            "dword": None if dword == "nullptr" else dword,
            "word_count": int(word_count),
            "dword_count": int(dword_count),
            "type": "single" if kind == "kSingle" else "range",
            "use_offset": int(use_offset),
        })
    if re.sub(r"[\s,]", "", CMAP_RECORD.sub("", body)):
        fail("%s: a CMap record was not understood" % records_file)

    used = set()
    for index, r in enumerate(records):
        word = tables.get(r["word"])
        if word is None or word.kind != "word":
            fail("%s: no word table %s" % (r["name"], r["word"]))
        width = 2 if r["type"] == "single" else 3
        if r["word_count"] * width != len(word.values):
            fail("%s: %d records of %d words, but %s has %d words" %
                 (r["name"], r["word_count"], width, r["word"], len(word.values)))
        used.add(r["word"])
        if r["dword"] is None:
            if r["dword_count"] != 0:
                fail("%s: a count without a double word table" % r["name"])
        else:
            dword = tables.get(r["dword"])
            if dword is None or dword.kind != "dword":
                fail("%s: no double word table %s" % (r["name"], r["dword"]))
            if r["dword_count"] * 4 != len(dword.values):
                fail("%s: double word count does not match %s" % (r["name"], r["dword"]))
            used.add(r["dword"])
        if not -128 <= r["use_offset"] <= 127:
            fail("%s: use offset out of range" % r["name"])
        target = index + r["use_offset"]
        if not 0 <= target < len(records):
            fail("%s: use offset leaves the array" % r["name"])
        if r["use_offset"] != 0 and records[target]["use_offset"] > 0:
            fail("%s: use chain goes forward" % r["name"])
    unused = sorted(set(tables) - used)
    if unused:
        fail("tables that no CMap record uses: %s" % ", ".join(unused))

    ordered = [tables[s] for s in sorted(tables)] + [cid2unicode]
    return ordered, records, array_symbol, cid2unicode, undefined


def rust_ident(symbol):
    return symbol.upper()


def generate(pdfium, crate):
    cmaps_dir = os.path.join(pdfium, "core", "fpdfapi", "cmaps")
    if not os.path.isdir(cmaps_dir):
        fail("%s is not a PDFium checkout" % pdfium)

    manifest = [
        "# Generated by tools/gen_cmaps.py from PDFium's core/fpdfapi/cmaps. Do not edit.",
        "# table <set> <C++ symbol> <kind> <16-bit words> <FNV-1a 64 of the words, little-endian>",
        "# cmap <set> <index> <name> <word table> <double word table or -> <word count>"
        " <double word count> <single|range> <use offset>",
    ]
    rs = [
        "// Copyright 2014 The PDFium Authors",
        "// Use of this source code is governed by a BSD-style license that can be",
        "// found in the LICENSE file.",
        "//",
        "// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com",
        "//",
        "// Ported from PDFium: core/fpdfapi/cmaps/{GB1,CNS1,Japan1,Korea1}/*.cpp,",
        "// cmaps_*.h, cmaps_*.inc, Adobe-*-UCS2_*.inc",
        "//",
        "// Generated by tools/gen_cmaps.py. Do not edit: run the script again.",
        "",
        "//! The tables of the predefined CMaps and the records that describe them.",
        "//!",
        "//! The numbers themselves are in `data/`, as 16-bit little-endian words; a",
        "//! table is named there, and in [`table`](crate::table), by its C++ symbol.",
        "",
        "use crate::{CMap, CMapType, Charset, WordTable};",
        "",
    ]
    idents = {}
    all_tables = []
    all_records = []
    undefined_all = []

    for directory, rust_set, header, records_file, cid2unicode_file in SETS:
        tables, records, array_symbol, cid2unicode, undefined = read_set(
            cmaps_dir, directory, header, records_file, cid2unicode_file)
        undefined_all += undefined
        os.makedirs(os.path.join(crate, "data", directory), exist_ok=True)
        wanted = set()
        for t in tables:
            ident = rust_ident(t.symbol)
            if idents.setdefault(ident, t.symbol) != t.symbol:
                fail("%s and %s get the same Rust name" % (t.symbol, idents[ident]))
            data = words_le(t.values)
            write_if_changed(os.path.join(crate, "data", t.file), data)
            wanted.add(t.symbol + ".bin")
            manifest.append("table %s %s %s %d %016x" %
                            (directory, t.symbol, t.kind, len(t.values), t.checksum))
            rs.append("static %s: [u8; %d] = *include_bytes!(\"../data/%s\");" %
                      (ident, len(data), t.file))
        for stale in sorted(set(os.listdir(os.path.join(crate, "data", directory))) - wanted):
            os.remove(os.path.join(crate, "data", directory, stale))
        rs.append("")

        rs.append("/// `%s`: the CMaps PDFium embeds for the Adobe-%s character collection." %
                  (array_symbol, directory))
        rs.append("pub static %s_CMAPS: [CMap; %d] = [" % (directory.upper(), len(records)))
        for index, r in enumerate(records):
            manifest.append("cmap %s %d %s %s %s %d %d %s %d" %
                            (directory, index, r["name"], r["word"], r["dword"] or "-",
                             r["word_count"], r["dword_count"], r["type"], r["use_offset"]))
            dword = "None" if r["dword"] is None else "Some(&%s)" % rust_ident(r["dword"])
            rs.append("    CMap::new(%s, &%s, %s, %d, %d, CMapType::%s, %d, Charset::%s, %d)," %
                      ('"%s"' % r["name"], rust_ident(r["word"]), dword, r["word_count"],
                       r["dword_count"], r["type"].capitalize(), r["use_offset"], rust_set,
                       index))
        rs.append("];")
        rs.append("")
        m = re.fullmatch(r"k(\w+)CID2Unicode_(\d+)", cid2unicode.symbol)
        if not m or m.group(1) != directory:
            fail("unexpected name %s" % cid2unicode.symbol)
        rs.append("/// `%s`: the Unicode value of each CID of Adobe-%s, indexed by CID." %
                  (cid2unicode.symbol, directory))
        rs.append("pub static %s_CID2UNICODE_%s: WordTable = WordTable::new(&%s);" %
                  (directory.upper(), m.group(2), rust_ident(cid2unicode.symbol)))
        rs.append("")
        all_tables += tables
        all_records += records

    rs.append("/// Every table by its C++ symbol, for [`table`](crate::table).")
    rs.append("pub(crate) static TABLES: [(&str, WordTable); %d] = [" % len(all_tables))
    for t in all_tables:
        rs.append("    (\"%s\", WordTable::new(&%s))," % (t.symbol, rust_ident(t.symbol)))
    rs.append("];")

    write_if_changed(os.path.join(crate, "data", "manifest.txt"), "\n".join(manifest) + "\n")
    write_if_changed(os.path.join(crate, "src", "tables.rs"), "\n".join(rs) + "\n")

    words = sum(len(t.values) for t in all_tables)
    print("cmaps: %d tables, %d words (%d bytes), %d CMap records" %
          (len(all_tables), words, words * 2, len(all_records)))
    if undefined_all:
        print("cmaps: declared in the headers but defined nowhere in PDFium, left out: %s" %
              ", ".join(undefined_all))


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    generate(sys.argv[1], os.path.join(root, "crates", "cmaps"))


if __name__ == "__main__":
    main()
