// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! What the tests that compare with generated files share.

#![allow(dead_code)]

use fontdata::FT_ADOBE_GLYPH_LIST;
use fontdata::chromefontdata::*;

/// FNV-1a, 64 bit: the checksum of `tools/pdfium_tables.py` and of the C++
/// programs of `tools/verify_data_cxx.py`.
pub struct Fnv(pub u64);

impl Fnv {
    pub fn new() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    pub fn byte(&mut self, b: u8) {
        self.0 = (self.0 ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.byte(b);
        }
    }

    pub fn of(bytes: &[u8]) -> u64 {
        let mut fnv = Fnv::new();
        fnv.bytes(bytes);
        fnv.0
    }
}

/// The lines of a generated file that are not comments, split into fields.
pub fn lines(text: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
    text.lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| line.split_whitespace().collect())
}

/// The font PDFium has under the given C++ name.
pub fn font(symbol: &str) -> &'static [u8] {
    match symbol {
        "kFoxitFixedFontData" => &FOXIT_FIXED_FONT_DATA,
        "kFoxitFixedBoldFontData" => &FOXIT_FIXED_BOLD_FONT_DATA,
        "kFoxitFixedBoldItalicFontData" => &FOXIT_FIXED_BOLD_ITALIC_FONT_DATA,
        "kFoxitFixedItalicFontData" => &FOXIT_FIXED_ITALIC_FONT_DATA,
        "kFoxitSansFontData" => &FOXIT_SANS_FONT_DATA,
        "kFoxitSansBoldFontData" => &FOXIT_SANS_BOLD_FONT_DATA,
        "kFoxitSansBoldItalicFontData" => &FOXIT_SANS_BOLD_ITALIC_FONT_DATA,
        "kFoxitSansItalicFontData" => &FOXIT_SANS_ITALIC_FONT_DATA,
        "kFoxitSerifFontData" => &FOXIT_SERIF_FONT_DATA,
        "kFoxitSerifBoldFontData" => &FOXIT_SERIF_BOLD_FONT_DATA,
        "kFoxitSerifBoldItalicFontData" => &FOXIT_SERIF_BOLD_ITALIC_FONT_DATA,
        "kFoxitSerifItalicFontData" => &FOXIT_SERIF_ITALIC_FONT_DATA,
        "kFoxitSymbolFontData" => &FOXIT_SYMBOL_FONT_DATA,
        "kFoxitDingbatsFontData" => &FOXIT_DINGBATS_FONT_DATA,
        "kFoxitSerifMMFontData" => &FOXIT_SERIF_MM_FONT_DATA,
        "kFoxitSansMMFontData" => &FOXIT_SANS_MM_FONT_DATA,
        other => panic!("no font {other}"),
    }
}

/// Every glyph name of the compressed list with its value, in the order of
/// the list: depth first, children in stored order. Written apart from the
/// functions under test, from the description of the format alone.
pub fn glyph_list_entries() -> Vec<(Vec<u8>, u16)> {
    fn node(list: &[u8], mut offset: usize, prefix: &[u8], out: &mut Vec<(Vec<u8>, u16)>) {
        let mut name = prefix.to_vec();
        loop {
            let c = list[offset];
            offset += 1;
            name.push(c & 0x7f);
            if c & 0x80 == 0 {
                break;
            }
        }
        let count = (list[offset] & 0x7f) as usize;
        if list[offset] & 0x80 != 0 {
            out.push((
                name.clone(),
                u16::from_be_bytes([list[offset + 1], list[offset + 2]]),
            ));
            offset += 3;
        } else {
            offset += 1;
        }
        for i in 0..count {
            let child = u16::from_be_bytes([list[offset + 2 * i], list[offset + 2 * i + 1]]);
            node(list, child as usize, &name, out);
        }
    }

    let list = &FT_ADOBE_GLYPH_LIST[..];
    assert_eq!(list[0], 0);
    let mut out = Vec::new();
    for i in 0..list[1] as usize {
        let child = u16::from_be_bytes([list[2 + 2 * i], list[3 + 2 * i]]);
        node(list, child as usize, &[], &mut out);
    }
    out
}

/// The checksum of the names and values, as `tools/gen_fontdata.py` makes
/// it: per entry the name, a zero byte, the value in two bytes little-endian.
pub fn entries_checksum(entries: &[(Vec<u8>, u16)]) -> u64 {
    let mut fnv = Fnv::new();
    for (name, value) in entries {
        fnv.bytes(name);
        fnv.byte(0);
        fnv.bytes(&value.to_le_bytes());
    }
    fnv.0
}
