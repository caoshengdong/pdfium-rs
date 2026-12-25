// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The tables as the crate hands them out against `data/manifest.txt`, in
//! which `tools/gen_cmaps.py` wrote down what it read from the C++ sources.

mod common;

use cmaps::{CMapType, Charset, embedded_charset, embedded_to_unicode, table, table_symbols};
use common::{Fnv, charset, lines};

const MANIFEST: &str = include_str!("../data/manifest.txt");

#[test]
fn tables_match_manifest() {
    let mut symbols = Vec::new();
    let mut words = 0;
    for fields in lines(MANIFEST).filter(|fields| fields[0] == "table") {
        let [_, _set, symbol, kind, count, checksum] = fields[..] else {
            panic!("malformed line {fields:?}");
        };
        let found = table(symbol).unwrap_or_else(|| panic!("no table {symbol}"));
        assert_eq!(
            found.len(),
            count.parse::<usize>().unwrap(),
            "length of {symbol}"
        );
        assert_eq!(found.iter().len(), found.len(), "iterator of {symbol}");
        assert_eq!(
            format!("{:016x}", Fnv::words(found.iter())),
            checksum,
            "checksum of {symbol}"
        );
        // The same through `get`, the accessor the lookups use.
        let by_index = (0..found.len()).map(|i| found.get(i).unwrap());
        assert_eq!(
            format!("{:016x}", Fnv::words(by_index)),
            checksum,
            "checksum of {symbol}"
        );
        assert_eq!(found.get(found.len()), None);
        let width = match kind {
            "dword" => 4,
            "word" | "cid2unicode" => 1,
            other => panic!("unknown kind {other}"),
        };
        assert_eq!(found.len() % width, 0, "{symbol}");
        symbols.push(symbol);
        words += found.len();
    }
    // The manifest and the crate name the same tables, in the same order.
    assert_eq!(symbols, table_symbols().collect::<Vec<_>>());
    assert_eq!(symbols.len(), 60);
    assert_eq!(words, 314_382);
    assert!(table("kNoSuchTable").is_none());
}

#[test]
fn cmap_records_match_manifest() {
    let mut counts = [0usize; 4];
    for fields in lines(MANIFEST).filter(|fields| fields[0] == "cmap") {
        let [
            _,
            set,
            index,
            name,
            word,
            dword,
            word_count,
            dword_count,
            kind,
            use_offset,
        ] = fields[..]
        else {
            panic!("malformed line {fields:?}");
        };
        let charset = charset(set);
        let index: usize = index.parse().unwrap();
        let cmap = embedded_charset(charset)
            .get(index)
            .unwrap_or_else(|| panic!("no {name}"));
        assert_eq!(cmap.name(), name);
        assert_eq!(cmap.charset(), charset, "{name}");
        assert_eq!(cmap.index(), index, "{name}");
        assert_eq!(
            cmap.word_count(),
            word_count.parse::<u16>().unwrap(),
            "{name}"
        );
        assert_eq!(
            cmap.dword_count(),
            dword_count.parse::<u16>().unwrap(),
            "{name}"
        );
        assert_eq!(
            cmap.use_offset(),
            use_offset.parse::<i8>().unwrap(),
            "{name}"
        );
        let (expected_type, width) = match kind {
            "single" => (CMapType::Single, 2),
            "range" => (CMapType::Range, 3),
            other => panic!("unknown type {other}"),
        };
        assert_eq!(cmap.word_map_type(), expected_type, "{name}");
        assert_eq!(Some(cmap.word_map()), table(word), "{name}");
        assert_eq!(
            cmap.word_map().len(),
            cmap.word_count() as usize * width,
            "{name}"
        );
        if dword == "-" {
            assert_eq!(cmap.dword_map(), None, "{name}");
            assert_eq!(cmap.dword_count(), 0, "{name}");
        } else {
            assert_eq!(cmap.dword_map(), table(dword), "{name}");
            assert_eq!(
                cmap.dword_map().unwrap().len(),
                cmap.dword_count() as usize * 4,
                "{name}"
            );
        }
        counts[Charset::ALL.iter().position(|c| *c == charset).unwrap()] += 1;
    }
    for (charset, count) in Charset::ALL.into_iter().zip(counts) {
        assert_eq!(embedded_charset(charset).len(), count, "{charset:?}");
    }
    assert_eq!(counts, [14, 14, 20, 11]);
}

#[test]
fn cid2unicode_tables_are_the_embedded_ones() {
    let expected = [
        (Charset::Gb1, "kGB1CID2Unicode_5", 30284),
        (Charset::Cns1, "kCNS1CID2Unicode_5", 19088),
        (Charset::Japan1, "kJapan1CID2Unicode_4", 15444),
        (Charset::Korea1, "kKorea1CID2Unicode_2", 18352),
    ];
    for (charset, symbol, len) in expected {
        assert_eq!(Some(embedded_to_unicode(charset)), table(symbol));
        assert_eq!(embedded_to_unicode(charset).len(), len);
        // The length is the one the manifest has for the table.
        let line = lines(MANIFEST).find(|fields| fields[0] == "table" && fields[2] == symbol);
        assert_eq!(line.unwrap()[4], len.to_string());
    }
    assert_eq!(cmaps::GB1_CID2UNICODE_5, embedded_to_unicode(Charset::Gb1));
    assert_eq!(
        cmaps::CNS1_CID2UNICODE_5,
        embedded_to_unicode(Charset::Cns1)
    );
    assert_eq!(
        cmaps::JAPAN1_CID2UNICODE_4,
        embedded_to_unicode(Charset::Japan1)
    );
    assert_eq!(
        cmaps::KOREA1_CID2UNICODE_2,
        embedded_to_unicode(Charset::Korea1)
    );
}
