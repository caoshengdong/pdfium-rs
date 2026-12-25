// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The data as the crate hands it out against `data/manifest.txt`, in which
//! `tools/gen_fontdata.py` wrote down what it read from the C++ sources.

mod common;

use std::path::Path;

use common::{Fnv, entries_checksum, font, glyph_list_entries, lines};
use fontdata::{
    FOXIT_FONTS, FT_ADOBE_GLYPH_LIST, NUM_STANDARD_FONTS, generic_sans_font_data,
    generic_serif_font_data, standard_font_data,
};

const MANIFEST: &str = include_str!("../data/manifest.txt");

/// The name of the font in a bare CFF font program: the one entry of its
/// Name INDEX, which follows the four byte header.
fn cff_name(data: &[u8]) -> &[u8] {
    assert_eq!(
        data[..3],
        [1, 0, 4],
        "CFF header: version 1.0, 4 bytes long"
    );
    assert!((1..=4).contains(&data[3]), "CFF offset size");
    assert_eq!(
        data[4..8],
        [0, 1, 1, 1],
        "Name INDEX: one name, offsets of one byte, first is 1"
    );
    &data[9..9 + data[8] as usize - 1]
}

/// The name of the font in a PFB file, after a walk through its segments.
fn pfb_name(data: &[u8]) -> &[u8] {
    let mut kinds = Vec::new();
    let mut at = 0;
    loop {
        assert_eq!(data[at], 0x80, "PFB segment marker");
        let kind = data[at + 1];
        if kind == 3 {
            assert_eq!(at + 2, data.len(), "the end marker ends the file");
            break;
        }
        kinds.push(kind);
        let length = u32::from_le_bytes(data[at + 2..at + 6].try_into().unwrap());
        at += 6 + length as usize;
    }
    assert_eq!(kinds, [1, 2, 1], "ASCII, binary, ASCII");
    let header = b"%!PS-AdobeFont-1.0: ";
    assert_eq!(&data[6..6 + header.len()], header);
    let name = &data[6 + header.len()..];
    &name[..name.iter().position(|&b| b == b' ').unwrap()]
}

#[test]
fn data_matches_manifest() {
    let data_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
    let mut fonts = 0;
    let mut total = 0;
    for fields in lines(MANIFEST).filter(|fields| fields[0] == "font") {
        let [_, role, symbol, file, kind, length, checksum, name] = fields[..] else {
            panic!("malformed line {fields:?}");
        };
        // By index, as PDFium hands the font out.
        let data = match role {
            "sans" => generic_sans_font_data(),
            "serif" => generic_serif_font_data(),
            index => {
                let index: usize = index.parse().unwrap();
                assert_eq!(index, fonts, "the standard fonts come first and in order");
                assert!(std::ptr::eq(
                    standard_font_data(index).unwrap(),
                    FOXIT_FONTS[index]
                ));
                standard_font_data(index).unwrap()
            }
        };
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
        // The same bytes as the static named like the C++ array, and as the file.
        assert!(std::ptr::eq(data, font(symbol)), "{symbol}");
        assert_eq!(data, std::fs::read(data_dir.join(file)).unwrap(), "{file}");
        // What the documentation says the file is.
        match kind {
            "cff" => {
                assert!(role != "sans" && role != "serif");
                assert_eq!(cff_name(data), name.as_bytes(), "{symbol}");
            }
            "pfb" => {
                assert!(role == "sans" || role == "serif");
                assert_eq!(pfb_name(data), name.as_bytes(), "{symbol}");
                let text = String::from_utf8_lossy(data);
                assert!(text.contains("/BlendAxisTypes") && text.contains("/WeightVector"));
            }
            other => panic!("unknown kind {other}"),
        }
        fonts += 1;
        total += data.len();
    }
    assert_eq!(fonts, NUM_STANDARD_FONTS + 2);
    assert_eq!(total, 445_077);
    assert_eq!(standard_font_data(NUM_STANDARD_FONTS), None);
    assert_eq!(standard_font_data(usize::MAX), None);
}

#[test]
fn glyph_list_matches_manifest() {
    let fields: Vec<_> = lines(MANIFEST)
        .filter(|fields| fields[0] == "glyph_list")
        .collect();
    let [_, symbol, file, length, checksum, names, names_checksum] = fields[0][..] else {
        panic!("malformed line {fields:?}");
    };
    assert_eq!(fields.len(), 1);
    assert_eq!(symbol, "ft_adobe_glyph_list");
    assert_eq!(FT_ADOBE_GLYPH_LIST.len(), length.parse::<usize>().unwrap());
    assert_eq!(format!("{:016x}", Fnv::of(&FT_ADOBE_GLYPH_LIST)), checksum);
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("data")
        .join(file);
    assert_eq!(FT_ADOBE_GLYPH_LIST[..], std::fs::read(path).unwrap()[..]);

    let entries = glyph_list_entries();
    assert_eq!(entries.len(), names.parse::<usize>().unwrap());
    assert_eq!(
        format!("{:016x}", entries_checksum(&entries)),
        names_checksum
    );
}

#[test]
fn manifest_has_nothing_else() {
    for fields in lines(MANIFEST) {
        assert!(matches!(fields[0], "font" | "glyph_list"), "{fields:?}");
    }
}
