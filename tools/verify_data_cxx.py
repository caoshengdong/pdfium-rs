#!/usr/bin/env python3
# Copyright 2014 The PDFium Authors
# Use of this source code is governed by a BSD-style license that can be
# found in the LICENSE file.
"""Asks PDFium's own C++ what the data of crates/cmaps and crates/fontdata
is and what the lookups through it give.

    python3 tools/verify_data_cxx.py /path/to/pdfium            # rewrite the references
    python3 tools/verify_data_cxx.py /path/to/pdfium --check    # compare with them

Two small programs are compiled against the checkout (a C++20 compiler is
needed, `$CXX` or `c++`); nothing of PDFium is built besides the files named
here.

  cmaps     includes the four cmaps_*.h, every table .cpp and fpdf_cmaps.cpp
            itself. It prints, for every table, its size and checksum as the
            compiler laid it out; for every CMap record, its fields and the
            checksums of the maps it points to; and checksums of
            CIDFromCharCode and CharCodeFromCID over the domains described at
            `CMAPS_MAIN`.
  fontdata  includes chromefontdata.h with the sixteen font .cpp, pstables.h
            and the glyph name functions cut out of fx_freetype.cpp (the rest
            of that file needs FreeType). It prints sizes and checksums of
            the fonts and of the glyph list, and checksums of
            FXFT_adobe_name_from_unicode and FXFT_unicode_from_adobe_name
            over the domains described at `FONTDATA_MAIN`.

The output goes to crates/<crate>/data/cxx_reference.txt. The Rust tests
`matches_cxx_reference` compute the same lines with the Rust port and compare.
With --check the script also compares the sizes and checksums with those of
data/manifest.txt, that is with what the Python generators read.
"""

import os
import re
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import gen_cmaps  # noqa: E402
from pdfium_tables import fail, read, write_if_changed  # noqa: E402

# PDFium's headers include Chromium's build/build_config.h, which is not part
# of a bare checkout. This is the little of it that the headers used here ask
# for, for the machine the script runs on.
BUILD_CONFIG = r"""
#ifndef BUILD_BUILD_CONFIG_H_
#define BUILD_BUILD_CONFIG_H_
#define BUILDFLAG_CAT_INDIRECT(a, b) a##b
#define BUILDFLAG_CAT(a, b) BUILDFLAG_CAT_INDIRECT(a, b)
#define BUILDFLAG(flag) (BUILDFLAG_CAT(BUILDFLAG_INTERNAL_, flag)())
#define BUILDFLAG_INTERNAL_IS_WIN() (0)
#define BUILDFLAG_INTERNAL_IS_ANDROID() (0)
#define BUILDFLAG_INTERNAL_IS_FUCHSIA() (0)
#define BUILDFLAG_INTERNAL_IS_NACL() (0)
#define BUILDFLAG_INTERNAL_IS_ASMJS() (0)
#define BUILDFLAG_INTERNAL_IS_CHROMEOS() (0)
#define BUILDFLAG_INTERNAL_IS_IOS() (0)
#define BUILDFLAG_INTERNAL_IS_POSIX() (1)
#if defined(__APPLE__)
#define BUILDFLAG_INTERNAL_IS_APPLE() (1)
#define BUILDFLAG_INTERNAL_IS_MAC() (1)
#define BUILDFLAG_INTERNAL_IS_LINUX() (0)
#else
#define BUILDFLAG_INTERNAL_IS_APPLE() (0)
#define BUILDFLAG_INTERNAL_IS_MAC() (0)
#define BUILDFLAG_INTERNAL_IS_LINUX() (1)
#endif
#define COMPILER_GCC 1
#if defined(__aarch64__)
#define ARCH_CPU_ARM_FAMILY 1
#define ARCH_CPU_ARM64 1
#elif defined(__x86_64__)
#define ARCH_CPU_X86_FAMILY 1
#define ARCH_CPU_X86_64 1
#endif
#define ARCH_CPU_64_BITS 1
#define ARCH_CPU_LITTLE_ENDIAN 1
#endif  // BUILD_BUILD_CONFIG_H_
"""

COMMON = r"""
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

#include <string>
#include <vector>

namespace check {

struct Fnv {
  uint64_t h = 0xcbf29ce484222325ull;
  void Byte(uint8_t b) { h = (h ^ b) * 0x100000001b3ull; }
  void Word(uint16_t v) {
    Byte(static_cast<uint8_t>(v & 0xff));
    Byte(static_cast<uint8_t>(v >> 8));
  }
  void DWord(uint32_t v) {
    Word(static_cast<uint16_t>(v & 0xffff));
    Word(static_cast<uint16_t>(v >> 16));
  }
};

}  // namespace check
"""

# The domain of CIDFromCharCode for the CMaps of one character collection:
# every code from 0 to 0xFFFF; then, for every entry of every double word map
# of the collection, in order, its high word and the ones before and after
# it, each with every low word from two below the entry's range to two above
# it. CharCodeFromCID, which searches the tables from their start for every
# CID, is asked for every CID from 0 to 0x7FFF (no collection has a CID above
# 30283), for every 257th from 0x8000 on, and for 0xFFFF. The results are
# hashed in that order, 16-bit ones as two bytes and 32-bit ones as four,
# little-endian. After the size of the domain comes the number of results
# that are not zero.
CMAPS_MAIN = r"""
namespace check {

template <size_t N>
void Table(const char* name, const uint16_t (&table)[N]) {
  Fnv fnv;
  for (uint16_t v : table) {
    fnv.Word(v);
  }
  printf("table %s %zu %016llx\n", name, N, (unsigned long long)fnv.h);
}

template <size_t N>
void Table(const char* name, const fxcmap::DWordCIDMap (&table)[N]) {
  Fnv fnv;
  for (const auto& e : table) {
    fnv.Word(e.hi_word_);
    fnv.Word(e.lo_word_low_);
    fnv.Word(e.lo_word_high_);
    fnv.Word(e.cid_);
  }
  printf("table %s %zu %016llx\n", name, N * 4, (unsigned long long)fnv.h);
}

template <size_t N>
void Set(const char* set, const fxcmap::CMap (&cmaps)[N]) {
  std::vector<uint32_t> codes;
  for (uint32_t code = 0; code <= 0xffff; ++code) {
    codes.push_back(code);
  }
  for (const auto& cmap : cmaps) {
    for (size_t i = 0; cmap.dword_map_ && i < cmap.dword_count_; ++i) {
      const fxcmap::DWordCIDMap& e = cmap.dword_map_[i];
      for (int hi = e.hi_word_ - 1; hi <= e.hi_word_ + 1; ++hi) {
        if (hi < 0 || hi > 0xffff) {
          continue;
        }
        for (int lo = e.lo_word_low_ - 2; lo <= e.lo_word_high_ + 2; ++lo) {
          if (lo < 0 || lo > 0xffff) {
            continue;
          }
          codes.push_back(static_cast<uint32_t>(hi) << 16 |
                          static_cast<uint32_t>(lo));
        }
      }
    }
  }

  std::vector<uint32_t> cids_asked;
  for (uint32_t cid = 0; cid <= 0x7fff; ++cid) {
    cids_asked.push_back(cid);
  }
  for (uint32_t cid = 0x8000; cid <= 0xffff; cid += 0x101) {
    cids_asked.push_back(cid);
  }
  cids_asked.push_back(0xffff);

  for (size_t index = 0; index < N; ++index) {
    const fxcmap::CMap& cmap = cmaps[index];
    const bool single = cmap.word_map_type_ == fxcmap::CMap::Type::kSingle;
    Fnv words;
    for (size_t i = 0; i < cmap.word_count_ * (single ? 2u : 3u); ++i) {
      words.Word(cmap.word_map_[i]);
    }
    Fnv dwords;
    for (size_t i = 0; cmap.dword_map_ && i < cmap.dword_count_; ++i) {
      dwords.Word(cmap.dword_map_[i].hi_word_);
      dwords.Word(cmap.dword_map_[i].lo_word_low_);
      dwords.Word(cmap.dword_map_[i].lo_word_high_);
      dwords.Word(cmap.dword_map_[i].cid_);
    }
    printf("cmap %s %zu %s %u %s %016llx %u %s %016llx %d\n", set, index,
           cmap.name_, cmap.word_count_, single ? "single" : "range",
           (unsigned long long)words.h, cmap.dword_count_,
           cmap.dword_map_ ? "dword" : "-", (unsigned long long)dwords.h,
           cmap.use_offset_);

    Fnv cids;
    size_t mapped = 0;
    for (uint32_t code : codes) {
      uint16_t cid = fxcmap::CIDFromCharCode(&cmap, code);
      mapped += cid != 0;
      cids.Word(cid);
    }
    printf("cid_from_char_code %s %zu %zu %zu %016llx\n", set, index,
           codes.size(), mapped, (unsigned long long)cids.h);

    Fnv charcodes;
    mapped = 0;
    for (uint32_t cid : cids_asked) {
      uint32_t code = fxcmap::CharCodeFromCID(&cmap, static_cast<uint16_t>(cid));
      mapped += code != 0;
      charcodes.DWord(code);
    }
    printf("char_code_from_cid %s %zu %zu %zu %016llx\n", set, index,
           cids_asked.size(), mapped, (unsigned long long)charcodes.h);
  }
}

}  // namespace check

int main() {
  using namespace fxcmap;
%(calls)s
  return 0;
}
"""

# The names and values of the glyph list are read out of the trie here, apart
# from the functions under test: depth first, children in stored order.
#
# The domain of FXFT_adobe_name_from_unicode, which searches the whole list
# for every value that has no name: for the value of every name of the list,
# in that order, the value before it, the value itself and the one after it
# (within 16 bits); then every 251st value from 0 on; then 0x10000 plus the
# value of each of the first 64 names (only 16 bits are compared). Hashed:
# each name followed by a zero byte. After the size of the domain comes the
# number of names that are not empty.
#
# The domain of FXFT_unicode_from_adobe_name:
#  1. every name of the glyph list, and with it: the name with ".alt" after it,
#     with "x" after it, without its last character, with "." before it, with
#     "." after its first character, and with bit 7 set in its first byte;
#  2. 40000 made-up names: one of the beginnings "uni", "u", "un", "U",
#     "uni.", "", then 0 to 9 characters out of "0123456789ABCDEFabcdefG."
#     and the bytes 0x80, 0xC1 and 0xFF, then one of the endings "", ".",
#     ".x", "x". The choices are the successive values `(x >> 33) % n` of
#     x = x * 6364136223846793005 + 1442695040888963407 (64 bits), from x = 1.
# Hashed: each result as four bytes, little-endian. After the size of the
# domain come the number of results with a value and the number with the
# variant bit.
FONTDATA_MAIN = r"""
namespace check {

void Entries(const uint8_t* list, size_t offset, std::string name,
             std::vector<std::string>* names, std::vector<uint16_t>* values,
             Fnv* fnv) {
  while (true) {
    uint8_t c = list[offset++];
    name.push_back(static_cast<char>(c & 0x7f));
    if (!(c & 0x80)) {
      break;
    }
  }
  size_t count = list[offset] & 0x7f;
  if (list[offset] & 0x80) {
    uint16_t value = static_cast<uint16_t>(list[offset + 1] << 8 | list[offset + 2]);
    for (char c : name) {
      fnv->Byte(static_cast<uint8_t>(c));
    }
    fnv->Byte(0);
    fnv->Word(value);
    names->push_back(name);
    values->push_back(value);
    offset += 3;
  } else {
    offset += 1;
  }
  for (size_t i = 0; i < count; ++i) {
    Entries(list, static_cast<size_t>(list[offset + 2 * i] << 8 | list[offset + 2 * i + 1]),
            name, names, values, fnv);
  }
}

struct Lcg {
  uint64_t x = 1;
  size_t Next(size_t n) {
    x = x * 6364136223846793005ull + 1442695040888963407ull;
    return static_cast<size_t>((x >> 33) % n);
  }
};

template <size_t N>
void Font(const char* name, const std::array<uint8_t, N>& font) {
  Fnv fnv;
  for (uint8_t b : font) {
    fnv.Byte(b);
  }
  printf("font %s %zu %016llx\n", name, N, (unsigned long long)fnv.h);
}

}  // namespace check

int main() {
  using namespace check;
%(calls)s

  const uint8_t* list = ft_adobe_glyph_list;
  Fnv list_fnv;
  for (uint8_t b : ft_adobe_glyph_list) {
    list_fnv.Byte(b);
  }
  std::vector<std::string> names;
  std::vector<uint16_t> values;
  Fnv entries_fnv;
  for (size_t i = 0; i < list[1]; ++i) {
    Entries(list, static_cast<size_t>(list[2 + 2 * i] << 8 | list[3 + 2 * i]), "",
            &names, &values, &entries_fnv);
  }
  printf("glyph_list ft_adobe_glyph_list %zu %016llx %zu %016llx\n",
         sizeof(ft_adobe_glyph_list), (unsigned long long)list_fnv.h,
         names.size(), (unsigned long long)entries_fnv.h);

  std::vector<uint32_t> asked;
  for (uint16_t value : values) {
    asked.push_back((value + 0xffffu) & 0xffffu);
    asked.push_back(value);
    asked.push_back((value + 1u) & 0xffffu);
  }
  for (uint32_t unicode = 0; unicode <= 0xffff; unicode += 251) {
    asked.push_back(unicode);
  }
  for (size_t i = 0; i < 64; ++i) {
    asked.push_back(0x10000u + values[i]);
  }
  Fnv from_unicode;
  size_t found = 0;
  for (uint32_t unicode : asked) {
    char buffer[64];
    FXFT_adobe_name_from_unicode(buffer, static_cast<wchar_t>(unicode));
    found += buffer[0] != 0;
    for (const char* p = buffer; *p; ++p) {
      from_unicode.Byte(static_cast<uint8_t>(*p));
    }
    from_unicode.Byte(0);
  }
  printf("adobe_name_from_unicode %zu %zu %016llx\n", asked.size(), found,
         (unsigned long long)from_unicode.h);

  std::vector<std::string> domain;
  for (const std::string& name : names) {
    domain.push_back(name);
    domain.push_back(name + ".alt");
    domain.push_back(name + "x");
    domain.push_back(name.substr(0, name.size() - 1));
    domain.push_back("." + name);
    domain.push_back(name.substr(0, 1) + "." + name.substr(1));
    std::string high = name;
    high[0] = static_cast<char>(static_cast<uint8_t>(high[0]) | 0x80);
    domain.push_back(high);
  }
  static const char* const kBeginnings[] = {"uni", "u", "un", "U", "uni.", ""};
  static const char kMiddle[] = "0123456789ABCDEFabcdefG.\x80\xc1\xff";
  static const char* const kEndings[] = {"", ".", ".x", "x"};
  Lcg lcg;
  for (int i = 0; i < 40000; ++i) {
    std::string name = kBeginnings[lcg.Next(6)];
    size_t length = lcg.Next(10);
    for (size_t j = 0; j < length; ++j) {
      name.push_back(kMiddle[lcg.Next(27)]);
    }
    name += kEndings[lcg.Next(4)];
    domain.push_back(name);
  }
  Fnv from_name;
  found = 0;
  size_t variants = 0;
  for (const std::string& name : domain) {
    uint32_t unicode = static_cast<uint32_t>(FXFT_unicode_from_adobe_name(name.c_str()));
    found += (unicode & 0x7fffffffu) != 0;
    variants += (unicode & 0x80000000u) != 0;
    from_name.DWord(unicode);
  }
  printf("unicode_from_adobe_name %zu %zu %zu %016llx\n", domain.size(), found,
         variants, (unsigned long long)from_name.h);
  return 0;
}
"""


def cmaps_source(pdfium):
    cmaps_dir = os.path.join(pdfium, "core", "fpdfapi", "cmaps")
    includes = []
    calls = []
    for directory, _, header, records_file, cid2unicode_file in gen_cmaps.SETS:
        tables, _, array_symbol, _, _ = gen_cmaps.read_set(
            cmaps_dir, directory, header, records_file, cid2unicode_file)
        includes.append('#include "core/fpdfapi/cmaps/%s/%s"' % (directory, header))
        for name in sorted(os.listdir(os.path.join(cmaps_dir, directory))):
            if name.endswith(".cpp"):
                includes.append('#include "core/fpdfapi/cmaps/%s/%s"' % (directory, name))
        for t in tables:
            calls.append('  check::Table("%s", %s);' % (t.symbol, t.symbol))
        calls.append('  check::Set("%s", %s);' % (directory, array_symbol))
    includes.append('#include "core/fpdfapi/cmaps/fpdf_cmaps.cpp"')
    return COMMON + "\n".join(includes) + "\n" + CMAPS_MAIN.replace("%(calls)s", "\n".join(calls))


def cut_function(text, signature):
    """A function of fx_freetype.cpp, from its signature to its closing brace."""
    start = text.find(signature)
    if start < 0:
        fail("fx_freetype.cpp: %r not found" % signature)
    end = text.find("\n}\n", start)
    if end < 0:
        fail("fx_freetype.cpp: end of %r not found" % signature)
    return text[start:end + 3]


def fontdata_source(pdfium):
    font_dir = os.path.join(pdfium, "core", "fxge", "fontdata", "chromefontdata")
    header = read(os.path.join(font_dir, "chromefontdata.h"))
    symbols = re.findall(r"\b(k\w+FontData)\s*;", header)
    includes = ['#include <array>', '#include "core/fxcrt/compiler_specific.h"',
                '#include "core/fxcrt/span.h"',
                '#include "core/fxge/fontdata/chromefontdata/chromefontdata.h"']
    for name in sorted(os.listdir(font_dir)):
        if name.endswith(".cpp"):
            includes.append('#include "core/fxge/fontdata/chromefontdata/%s"' % name)
    freetype = read(os.path.join(pdfium, "core", "fxge", "freetype", "fx_freetype.cpp"))
    variant_bit = re.search(r"constexpr uint32_t kVariantBit = \w+;", freetype)
    if not variant_bit:
        fail("fx_freetype.cpp: kVariantBit not found")
    cut = "\n".join([
        # What FreeType's headers would have given.
        "typedef int FT_Int;",
        "typedef unsigned int FT_UInt32;",
        "#define FT_CONFIG_OPTION_ADOBE_GLYPH_LIST",
        "#define DEFINE_PS_TABLES",
        "#define DEFINE_PS_TABLES_DATA",
        '#include "third_party/freetype/include/pstables.h"',
        variant_bit.group(0),
        cut_function(freetype, "bool SearchNode("),
        cut_function(freetype, "int FXFT_unicode_from_adobe_name("),
        cut_function(freetype, "void FXFT_adobe_name_from_unicode("),
    ])
    calls = ['  Font("%s", %s);' % (s, s) for s in symbols]
    return (COMMON + "\n".join(includes) + "\n" + cut + "\n" +
            FONTDATA_MAIN.replace("%(calls)s", "\n".join(calls)))


def run(pdfium, name, source, work):
    with open(os.path.join(work, "build", "build_config.h"), "w") as f:
        f.write(BUILD_CONFIG)
    cpp = os.path.join(work, name + ".cc")
    exe = os.path.join(work, name)
    with open(cpp, "w") as f:
        f.write(source)
    cxx = os.environ.get("CXX", "c++")
    command = [cxx, "-std=c++20", "-O1", "-w", "-I", os.path.abspath(pdfium), "-I", work,
               "-o", exe, cpp]
    result = subprocess.run(command, capture_output=True, text=True)
    if result.returncode != 0:
        sys.stderr.write(result.stderr[-6000:])
        fail("the %s check did not compile" % name)
    return subprocess.run([exe], capture_output=True, text=True, check=True).stdout


def manifest_lines(path, kind):
    return [line.split() for line in read(path).splitlines() if line.startswith(kind + " ")]


def compare_with_manifests(root, cmaps_out, fontdata_out):
    """The sizes and checksums C++ printed against those the generators wrote."""
    problems = []

    def lines(output, kind):
        return [line.split() for line in output.splitlines() if line.startswith(kind + " ")]

    manifest = os.path.join(root, "crates", "cmaps", "data", "manifest.txt")
    ours = {f[2]: (f[4], f[5]) for f in manifest_lines(manifest, "table")}
    theirs = {f[1]: (f[2], f[3]) for f in lines(cmaps_out, "table")}
    if ours != theirs:
        problems.append("cmaps: the tables of manifest.txt differ from those of the C++")
    ours = [(f[1], f[2], f[3], f[6], f[8], f[7], f[9]) for f in manifest_lines(manifest, "cmap")]
    theirs = [(f[1], f[2], f[3], f[4], f[5], f[7], f[10]) for f in lines(cmaps_out, "cmap")]
    if ours != theirs:
        problems.append("cmaps: the CMap records of manifest.txt differ from those of the C++")

    manifest = os.path.join(root, "crates", "fontdata", "data", "manifest.txt")
    ours = {f[2]: (f[5], f[6]) for f in manifest_lines(manifest, "font")}
    theirs = {f[1]: (f[2], f[3]) for f in lines(fontdata_out, "font")}
    if ours != theirs:
        problems.append("fontdata: the fonts of manifest.txt differ from those of the C++")
    ours = [(f[3], f[4], f[5], f[6]) for f in manifest_lines(manifest, "glyph_list")]
    theirs = [(f[2], f[3], f[4], f[5]) for f in lines(fontdata_out, "glyph_list")]
    if ours != theirs:
        problems.append("fontdata: the glyph list of manifest.txt differs from that of the C++")
    return problems


def main():
    args = [a for a in sys.argv[1:] if a != "--check"]
    check = "--check" in sys.argv[1:]
    if len(args) != 1:
        sys.exit(__doc__)
    pdfium = args[0]
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    header = "# Generated by tools/verify_data_cxx.py: what PDFium's C++ gives. Do not edit.\n"

    with tempfile.TemporaryDirectory() as work:
        os.makedirs(os.path.join(work, "build"))
        cmaps_out = run(pdfium, "cmaps", cmaps_source(pdfium), work)
        fontdata_out = run(pdfium, "fontdata", fontdata_source(pdfium), work)

    problems = compare_with_manifests(root, cmaps_out, fontdata_out)
    for crate, output in (("cmaps", cmaps_out), ("fontdata", fontdata_out)):
        path = os.path.join(root, "crates", crate, "data", "cxx_reference.txt")
        if check:
            if not os.path.exists(path) or read(path) != header + output:
                problems.append("%s: data/cxx_reference.txt differs from what the C++ gives" %
                                crate)
        else:
            write_if_changed(path, header + output)
        print("%s: %d lines from the C++" % (crate, output.count("\n")))
    for problem in problems:
        print("MISMATCH " + problem)
    if problems:
        sys.exit(1)
    print("the C++ agrees with data/manifest.txt of both crates" +
          (" and with data/cxx_reference.txt" if check else ""))


if __name__ == "__main__":
    main()
