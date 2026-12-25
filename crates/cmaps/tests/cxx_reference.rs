// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The tables and the lookups against `data/cxx_reference.txt`: what a
//! program compiled from PDFium's own sources printed for them. The lines
//! and the domains of the lookups are described in
//! `tools/verify_data_cxx.py`, which writes the file.

mod common;

use cmaps::{CMapType, Charset, char_code_from_cid, cid_from_char_code, embedded_charset, table};
use common::{Fnv, charset, lines};

const REFERENCE: &str = include_str!("../data/cxx_reference.txt");

/// The character codes `CIDFromCharCode` is asked for, for the CMaps of
/// one collection: all up to `0xFFFF`, then the neighbourhood of every
/// entry of every double word map of the collection.
fn char_codes(charset: Charset) -> Vec<u32> {
    let mut codes: Vec<u32> = (0..=0xffff).collect();
    for cmap in embedded_charset(charset) {
        for entry in cmap.dword_cid_maps() {
            let hi = entry.hi_word as i32;
            for hi in hi - 1..=hi + 1 {
                if !(0..=0xffff).contains(&hi) {
                    continue;
                }
                for lo in entry.lo_word_low as i32 - 2..=entry.lo_word_high as i32 + 2 {
                    if (0..=0xffff).contains(&lo) {
                        codes.push((hi as u32) << 16 | lo as u32);
                    }
                }
            }
        }
    }
    codes
}

/// The lines the C++ program prints for one collection, made with the Rust
/// port.
fn lines_of(charset: Charset) -> Vec<String> {
    let set = charset.ordering();
    let codes = char_codes(charset);
    // The CIDs `CharCodeFromCID` is asked for: all that a collection can
    // have, and a sample of the rest.
    let cids_asked: Vec<u16> = (0..=0x7fff)
        .chain((0x8000..=0xffff).step_by(0x101))
        .chain([0xffff])
        .collect();
    assert_eq!(cids_asked.len(), 32897);
    let mut out = Vec::new();
    for (index, cmap) in embedded_charset(charset).iter().enumerate() {
        let kind = match cmap.word_map_type() {
            CMapType::Single => "single",
            CMapType::Range => "range",
        };
        // The maps as the lookups see them: entry by entry.
        let mut words = Fnv::new();
        match cmap.word_map_type() {
            CMapType::Single => {
                for i in 0..cmap.word_count() as usize {
                    let entry = cmap.single_cmap(i).unwrap();
                    words.word(entry.code);
                    words.word(entry.cid);
                }
                assert!(
                    cmap.single_cmaps()
                        .eq((0..).map_while(|i| cmap.single_cmap(i)))
                );
            }
            CMapType::Range => {
                for i in 0..cmap.word_count() as usize {
                    let entry = cmap.range_cmap(i).unwrap();
                    words.word(entry.low);
                    words.word(entry.high);
                    words.word(entry.cid);
                }
                assert!(
                    cmap.range_cmaps()
                        .eq((0..).map_while(|i| cmap.range_cmap(i)))
                );
            }
        }
        let mut dwords = Fnv::new();
        for i in 0..cmap.dword_count() as usize {
            let entry = cmap.dword_cid_map(i).unwrap();
            dwords.word(entry.hi_word);
            dwords.word(entry.lo_word_low);
            dwords.word(entry.lo_word_high);
            dwords.word(entry.cid);
        }
        assert!(
            cmap.dword_cid_maps()
                .eq((0..).map_while(|i| cmap.dword_cid_map(i)))
        );
        out.push(format!(
            "cmap {set} {index} {} {} {kind} {:016x} {} {} {:016x} {}",
            cmap.name(),
            cmap.word_count(),
            words.0,
            cmap.dword_count(),
            if cmap.dword_map().is_some() {
                "dword"
            } else {
                "-"
            },
            dwords.0,
            cmap.use_offset(),
        ));

        let mut cids = Fnv::new();
        let mut mapped = 0;
        for &code in &codes {
            let cid = cid_from_char_code(cmap, code);
            mapped += (cid != 0) as usize;
            cids.word(cid);
        }
        out.push(format!(
            "cid_from_char_code {set} {index} {} {mapped} {:016x}",
            codes.len(),
            cids.0
        ));

        let mut charcodes = Fnv::new();
        let mut mapped = 0;
        for &cid in &cids_asked {
            let code = char_code_from_cid(cmap, cid);
            mapped += (code != 0) as usize;
            charcodes.dword(code);
        }
        out.push(format!(
            "char_code_from_cid {set} {index} {} {mapped} {:016x}",
            cids_asked.len(),
            charcodes.0
        ));
    }
    out
}

/// The lines of the reference for one collection.
fn reference_of(charset: Charset) -> Vec<String> {
    lines(REFERENCE)
        .filter(|fields| fields[0] != "table" && common::charset(fields[1]) == charset)
        .map(|fields| fields.join(" "))
        .collect()
}

fn check(charset: Charset) {
    let expected = reference_of(charset);
    let actual = lines_of(charset);
    assert_eq!(expected.len(), embedded_charset(charset).len() * 3);
    for (expected, actual) in expected.iter().zip(&actual) {
        assert_eq!(actual, expected);
    }
    assert_eq!(actual.len(), expected.len());
}

#[test]
fn gb1_matches_cxx_reference() {
    check(Charset::Gb1);
}

#[test]
fn cns1_matches_cxx_reference() {
    check(Charset::Cns1);
}

#[test]
fn japan1_matches_cxx_reference() {
    check(Charset::Japan1);
}

#[test]
fn korea1_matches_cxx_reference() {
    check(Charset::Korea1);
}

#[test]
fn tables_match_cxx_reference() {
    let mut count = 0;
    for fields in lines(REFERENCE).filter(|fields| fields[0] == "table") {
        let [_, symbol, words, checksum] = fields[..] else {
            panic!("malformed line {fields:?}");
        };
        let found = table(symbol).unwrap_or_else(|| panic!("no table {symbol}"));
        assert_eq!(
            found.len(),
            words.parse::<usize>().unwrap(),
            "length of {symbol}"
        );
        assert_eq!(
            format!("{:016x}", Fnv::words(found.iter())),
            checksum,
            "checksum of {symbol}"
        );
        count += 1;
    }
    assert_eq!(count, cmaps::table_symbols().count());
}

#[test]
fn every_reference_line_is_checked() {
    // Nothing in the file but the kinds of line the tests above read.
    let mut kinds: Vec<&str> = lines(REFERENCE).map(|fields| fields[0]).collect();
    kinds.sort_unstable();
    kinds.dedup();
    assert_eq!(
        kinds,
        ["char_code_from_cid", "cid_from_char_code", "cmap", "table"]
    );
    for fields in lines(REFERENCE).filter(|fields| fields[0] != "table") {
        charset(fields[1]);
    }
}
