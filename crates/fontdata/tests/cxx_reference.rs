// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The data and the glyph name functions against `data/cxx_reference.txt`:
//! what a program compiled from PDFium's own sources printed for them. The
//! lines and the domains of the functions are described in
//! `tools/verify_data_cxx.py`, which writes the file.

mod common;

use common::{Fnv, entries_checksum, font, glyph_list_entries, lines};
use fontdata::{
    FT_ADOBE_GLYPH_LIST, VARIANT_BIT, fxft_adobe_name_from_unicode, fxft_unicode_from_adobe_name,
};

const REFERENCE: &str = include_str!("../data/cxx_reference.txt");

fn reference(kind: &str) -> Vec<String> {
    lines(REFERENCE)
        .filter(|fields| fields[0] == kind)
        .map(|fields| fields.join(" "))
        .collect()
}

#[test]
fn fonts_match_cxx_reference() {
    let mut count = 0;
    for fields in lines(REFERENCE).filter(|fields| fields[0] == "font") {
        let [_, symbol, length, checksum] = fields[..] else {
            panic!("malformed line {fields:?}");
        };
        let data = font(symbol);
        assert_eq!(
            data.len(),
            length.parse::<usize>().unwrap(),
            "length of {symbol}"
        );
        assert_eq!(
            format!("{:016x}", Fnv::of(data)),
            checksum,
            "checksum of {symbol}"
        );
        count += 1;
    }
    assert_eq!(count, 16);
}

#[test]
fn glyph_list_matches_cxx_reference() {
    let entries = glyph_list_entries();
    let line = format!(
        "glyph_list ft_adobe_glyph_list {} {:016x} {} {:016x}",
        FT_ADOBE_GLYPH_LIST.len(),
        Fnv::of(&FT_ADOBE_GLYPH_LIST),
        entries.len(),
        entries_checksum(&entries)
    );
    assert_eq!(reference("glyph_list"), [line]);
}

#[test]
fn adobe_name_from_unicode_matches_cxx_reference() {
    // The values asked for: those around the value of every name, a sample
    // of all, and some above 16 bits.
    let entries = glyph_list_entries();
    let mut asked: Vec<u32> = Vec::new();
    for &(_, value) in &entries {
        let value = value as u32;
        asked.extend([(value + 0xffff) & 0xffff, value, (value + 1) & 0xffff]);
    }
    asked.extend((0..=0xffffu32).step_by(251));
    asked.extend(
        entries[..64]
            .iter()
            .map(|&(_, value)| 0x10000 + value as u32),
    );

    let mut fnv = Fnv::new();
    let mut found = 0;
    for &unicode in &asked {
        let name = fxft_adobe_name_from_unicode(unicode);
        found += !name.is_empty() as usize;
        fnv.bytes(name.as_bytes());
        fnv.byte(0);
    }
    let line = format!(
        "adobe_name_from_unicode {} {found} {:016x}",
        asked.len(),
        fnv.0
    );
    assert_eq!(reference("adobe_name_from_unicode"), [line]);
}

/// The successive choices of the made-up names.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) % n as u64) as usize
    }
}

#[test]
fn unicode_from_adobe_name_matches_cxx_reference() {
    let mut domain: Vec<Vec<u8>> = Vec::new();
    for (name, _) in glyph_list_entries() {
        domain.push(name.clone());
        domain.push([&name[..], b".alt"].concat());
        domain.push([&name[..], b"x"].concat());
        domain.push(name[..name.len() - 1].to_vec());
        domain.push([b".", &name[..]].concat());
        domain.push([&name[..1], b".", &name[1..]].concat());
        let mut high = name.clone();
        high[0] |= 0x80;
        domain.push(high);
    }
    const BEGINNINGS: [&[u8]; 6] = [b"uni", b"u", b"un", b"U", b"uni.", b""];
    const MIDDLE: &[u8; 27] = b"0123456789ABCDEFabcdefG.\x80\xc1\xff";
    const ENDINGS: [&[u8]; 4] = [b"", b".", b".x", b"x"];
    let mut lcg = Lcg(1);
    for _ in 0..40000 {
        let mut name = BEGINNINGS[lcg.next(6)].to_vec();
        let length = lcg.next(10);
        for _ in 0..length {
            name.push(MIDDLE[lcg.next(27)]);
        }
        name.extend_from_slice(ENDINGS[lcg.next(4)]);
        domain.push(name);
    }

    let mut fnv = Fnv::new();
    let mut found = 0;
    let mut variants = 0;
    for name in &domain {
        let unicode = fxft_unicode_from_adobe_name(name);
        found += (unicode & !VARIANT_BIT != 0) as usize;
        variants += (unicode & VARIANT_BIT != 0) as usize;
        fnv.bytes(&unicode.to_le_bytes());
    }
    let line = format!(
        "unicode_from_adobe_name {} {found} {variants} {:016x}",
        domain.len(),
        fnv.0
    );
    assert_eq!(reference("unicode_from_adobe_name"), [line]);
}

#[test]
fn every_reference_line_is_checked() {
    for fields in lines(REFERENCE) {
        assert!(
            matches!(
                fields[0],
                "font" | "glyph_list" | "adobe_name_from_unicode" | "unicode_from_adobe_name"
            ),
            "{fields:?}"
        );
    }
    assert_eq!(lines(REFERENCE).count(), 19);
}
