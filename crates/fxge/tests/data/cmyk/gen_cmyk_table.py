#!/usr/bin/env python3
"""Makes src/dib/cmyk_to_srgb/table.rs from the kCMYK table of PDFium's
core/fxge/dib/cfx_cmyk_to_srgb.cpp, or checks an existing one against it.

usage: gen_cmyk_table.py <pdfium-src> <out.rs>          write the table
       gen_cmyk_table.py --check <pdfium-src> <table.rs> compare, exit 1 on a difference
       gen_cmyk_table.py --digest <table.rs>             print the SHA-256 of the 19683 table bytes

Run from anywhere; no path is taken from the current directory.
"""
import hashlib
import re
import sys

ENTRIES = 9 * 9 * 9 * 9


def cxx_table(pdfium_src):
    path = pdfium_src.rstrip("/") + "/core/fxge/dib/cfx_cmyk_to_srgb.cpp"
    text = open(path, encoding="utf-8").read()
    start = text.index("kCMYK = {{")
    end = text.index("}};", start)
    body = text[start + len("kCMYK = {{"):end]
    triples = re.findall(r"\{\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*\}", body)
    # Nothing but triples, commas and white space may be in the initializer.
    rest = re.sub(r"\{\s*\d+\s*,\s*\d+\s*,\s*\d+\s*\}", "", body)
    if rest.replace(",", "").strip():
        raise SystemExit("unexpected text in the table: %r" % rest.strip()[:80])
    table = [tuple(int(v) for v in t) for t in triples]
    if len(table) != ENTRIES:
        raise SystemExit("expected %d entries, found %d" % (ENTRIES, len(table)))
    if any(v > 255 for t in table for v in t):
        raise SystemExit("a component does not fit a byte")
    return table


def rust_table(path):
    text = open(path, encoding="utf-8").read()
    start = text.index("pub(super) static CMYK")
    start = text.index("= [", start)
    end = text.index("];", start)
    triples = re.findall(r"\[\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*\]", text[start:end])
    return [tuple(int(v) for v in t) for t in triples]


def digest(table):
    return hashlib.sha256(bytes(v for t in table for v in t)).hexdigest()


HEADER = """\
// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/dib/cfx_cmyk_to_srgb.cpp

//! `kCMYK`: the table of `AdobeCmykToStandardRgb`.
//!
//! Made by `tests/data/cmyk/gen_cmyk_table.py` from the C++ source; do not
//! edit. SHA-256 of the %d bytes: %s

/// `kCMYK`: a 4-dimensional array, each dimension indexed by [0..8], of
/// red, green and blue.
#[rustfmt::skip]
pub(super) static CMYK: [[u8; 3]; 9 * 9 * 9 * 9] = [
"""


def write(table, out):
    lines = []
    for i in range(0, len(table), 6):
        row = ", ".join("[%d, %d, %d]" % t for t in table[i:i + 6])
        lines.append("    " + row + ",\n")
    with open(out, "w", encoding="utf-8") as f:
        f.write(HEADER % (len(table) * 3, digest(table)))
        f.writelines(lines)
        f.write("];\n")


def main(argv):
    if len(argv) == 3 and argv[1] == "--digest":
        print(digest(rust_table(argv[2])))
        return 0
    if len(argv) == 4 and argv[1] == "--check":
        cxx = cxx_table(argv[2])
        rust = rust_table(argv[3])
        if cxx != rust:
            bad = [i for i, (a, b) in enumerate(zip(cxx, rust)) if a != b]
            print("DIFFERENT: %d C++ entries, %d Rust entries, first difference at %s"
                  % (len(cxx), len(rust), bad[:1]))
            return 1
        print("identical: %d entries, sha256 %s" % (len(cxx), digest(cxx)))
        return 0
    if len(argv) == 3:
        write(cxx_table(argv[1]), argv[2])
        return 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
