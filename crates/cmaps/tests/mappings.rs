// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Known mappings through the embedded CMaps.
//!
//! PDFium has no unit test of its own for fpdf_cmaps.cpp. The expected CIDs
//! here were read out of the tables with a separate, plain search (a linear
//! scan in Python over `data/`), and the Unicode value each CID then gets is
//! the character the code stands for in its encoding, which is a check of
//! the tables from the outside.

use cmaps::{
    CMap, CMapType, Charset, char_code_from_cid, cid_from_char_code,
    embedded_charcode_from_unicode, embedded_charset, embedded_to_unicode,
    embedded_unicode_from_charcode, find_embedded_cmap, unicode_from_cid,
};

fn cmap(charset: Charset, name: &str) -> &'static CMap {
    find_embedded_cmap(embedded_charset(charset), name).unwrap_or_else(|| panic!("no {name}"))
}

/// Checks `(CMap, character code, CID, Unicode of the CID)` rows.
fn check(charset: Charset, rows: &[(&str, u32, u16, u16)]) {
    for &(name, charcode, cid, unicode) in rows {
        let cmap = cmap(charset, name);
        assert_eq!(
            cid_from_char_code(cmap, charcode),
            cid,
            "{name} {charcode:#x}"
        );
        assert_eq!(
            cmap.cid_from_char_code(charcode),
            cid,
            "{name} {charcode:#x}"
        );
        assert_eq!(
            unicode_from_cid(charset, cid),
            unicode,
            "{name} {charcode:#x}"
        );
        let expected = if cid == 0 { 0 } else { unicode };
        assert_eq!(
            embedded_unicode_from_charcode(cmap, charset, charcode),
            expected,
            "{name} {charcode:#x}"
        );
    }
}

#[test]
fn gb1_mappings() {
    check(
        Charset::Gb1,
        &[
            // U+4E2D, "middle", is D6D0 in GB 2312 and GBK.
            ("GB-EUC-H", 0xd6d0, 4559, 0x4e2d),
            ("GBK-EUC-H", 0xd6d0, 4559, 0x4e2d),
            ("GBK-EUC-V", 0xd6d0, 4559, 0x4e2d),
            ("GBKp-EUC-H", 0xd6d0, 4559, 0x4e2d),
            ("GBK2K-H", 0xd6d0, 4559, 0x4e2d),
            ("UniGB-UCS2-H", 0x4e2d, 4559, 0x4e2d),
            ("UniGB-UTF16-H", 0x4e2d, 4559, 0x4e2d),
            // The first and the last range of GBK-EUC-H.
            ("GBK-EUC-H", 0x0020, 7716, 0x0020),
            ("GBK-EUC-H", 0x0041, 846, 0x0041),
            ("GBK-EUC-H", 0x8140, 10072, 0x4e02),
            ("GBK-EUC-H", 0xfea0, 22126, 0x9fbb),
            ("GBK-EUC-H", 0xfea1, 0, 0xfffd),
            ("GBK-EUC-H", 0x0080, 0, 0xfffd),
            // GBKp-EUC-H has one range of its own and uses GBK-EUC-H two
            // records before it; Latin is proportional there.
            ("GBKp-EUC-H", 0x0041, 34, 0x0041),
            ("UniGB-UCS2-H", 0x0041, 34, 0x0041),
            // The ideographic comma has a vertical form, which the -V maps
            // give; what they do not have comes from the -H map.
            ("GBK-EUC-H", 0xa1a2, 97, 0x3001),
            ("GBK-EUC-V", 0xa1a2, 575, 0x3001),
            ("UniGB-UCS2-H", 0x3001, 97, 0x3001),
            ("UniGB-UCS2-V", 0x3001, 575, 0x3001),
            // Four byte codes of GB 18030, in the double word map of
            // GBK2K-H; GBK2K-V reaches it through its use chain.
            ("GBK2K-H", 0x8130_8436, 22354, 0x00a5),
            ("GBK2K-H", 0x8138_fd39, 22429, 0x2e82),
            ("GBK2K-V", 0x8130_8436, 22354, 0x00a5),
            ("GBK2K-H", 0x8130_8435, 0, 0xfffd),
            ("GBK-EUC-H", 0x8130_8436, 0, 0xfffd),
        ],
    );
}

#[test]
fn japan1_mappings() {
    check(
        Charset::Japan1,
        &[
            // U+3042, hiragana A, in Shift-JIS, JIS and EUC.
            ("90ms-RKSJ-H", 0x82a0, 843, 0x3042),
            ("90ms-RKSJ-V", 0x82a0, 843, 0x3042),
            ("90msp-RKSJ-H", 0x82a0, 843, 0x3042),
            ("83pv-RKSJ-H", 0x82a0, 843, 0x3042),
            ("H", 0x2422, 843, 0x3042),
            ("EUC-H", 0xa4a2, 843, 0x3042),
            ("UniJIS-UCS2-H", 0x3042, 843, 0x3042),
            ("UniJIS-UCS2-V", 0x3042, 843, 0x3042),
            ("UniJIS-UCS2-HW-H", 0x3042, 843, 0x3042),
            ("UniJIS-UTF16-H", 0x3042, 843, 0x3042),
            // U+4E00, "one".
            ("90ms-RKSJ-H", 0x88ea, 1200, 0x4e00),
            ("UniJIS-UCS2-H", 0x4e00, 1200, 0x4e00),
            // Latin: half width in 90ms, proportional in 90msp and Unicode.
            ("90ms-RKSJ-H", 0x0041, 264, 0x0041),
            ("90msp-RKSJ-H", 0x0041, 34, 0x0041),
            ("UniJIS-UCS2-H", 0x0041, 34, 0x0041),
            ("UniJIS-UCS2-HW-H", 0x0041, 264, 0x0041),
            // Half width katakana A.
            ("90ms-RKSJ-H", 0x00b1, 343, 0xff71),
            // The ideographic comma and its vertical form.
            ("90ms-RKSJ-H", 0x8141, 634, 0x3001),
            ("90ms-RKSJ-V", 0x8141, 7887, 0x3001),
            ("UniJIS-UCS2-H", 0x3001, 634, 0x3001),
            ("UniJIS-UCS2-V", 0x3001, 7887, 0x3001),
        ],
    );
}

#[test]
fn korea1_mappings() {
    check(
        Charset::Korea1,
        &[
            // U+AC00, the first hangul syllable.
            ("KSCms-UHC-H", 0xb0a1, 1086, 0xac00),
            ("KSCpc-EUC-H", 0xb0a1, 1086, 0xac00),
            ("UniKS-UCS2-H", 0xac00, 1086, 0xac00),
            ("UniKS-UTF16-H", 0xac00, 1086, 0xac00),
            // U+AC02 is in the extension of UHC, not in KS X 1001.
            ("KSCms-UHC-H", 0x8141, 9333, 0xac02),
            ("KSC-EUC-H", 0x8141, 0, 0xfffd),
            ("KSCms-UHC-H", 0x0041, 34, 0x0041),
            ("KSCms-UHC-HW-H", 0x0041, 8127, 0x0041),
            ("UniKS-UTF16-H", 0x0041, 34, 0x0041),
            ("KSCms-UHC-H", 0xa1a2, 102, 0x3001),
            ("KSCms-UHC-V", 0xa1a2, 8056, 0x3001),
        ],
    );
}

#[test]
fn cns1_mappings() {
    check(
        Charset::Cns1,
        &[
            // U+4E00, "one", is A440 in Big5 and C4A1 in EUC-TW.
            ("B5pc-H", 0xa440, 595, 0x4e00),
            ("ETen-B5-H", 0xa440, 595, 0x4e00),
            ("ETenms-B5-H", 0xa440, 595, 0x4e00),
            ("HKscs-B5-H", 0xa440, 595, 0x4e00),
            ("CNS-EUC-H", 0xc4a1, 595, 0x4e00),
            ("UniCNS-UCS2-H", 0x4e00, 595, 0x4e00),
            ("UniCNS-UTF16-H", 0x4e00, 595, 0x4e00),
            ("B5pc-H", 0x0041, 34, 0x0041),
            ("ETen-B5-H", 0x0041, 13681, 0x0041),
            ("ETenms-B5-H", 0x0041, 34, 0x0041),
            ("UniCNS-UTF16-H", 0x0041, 34, 0x0041),
            ("B5pc-H", 0xa14b, 110, 0x22ef),
            ("B5pc-V", 0xa14b, 13646, 0xfe19),
            // Four byte codes of EUC-TW: planes 1 and 2 of CNS 11643.
            ("CNS-EUC-H", 0x8ea1_a1a1, 99, 0x3000),
            ("CNS-EUC-V", 0x8ea1_a1a1, 99, 0x3000),
            ("CNS-EUC-H", 0x8ea2_a1a1, 5996, 0x4e42),
        ],
    );
}

#[test]
fn identity_cmaps_are_not_embedded() {
    // CPDF_CMap answers Identity-H and Identity-V itself; no collection has
    // a record for them, nor for a name that is only close.
    for charset in Charset::ALL {
        let cmaps = embedded_charset(charset);
        for name in [
            "Identity-H",
            "Identity-V",
            "",
            "gbk-euc-h",
            "GBK-EUC-H ",
            "/GBK-EUC-H",
        ] {
            assert!(
                find_embedded_cmap(cmaps, name).is_none(),
                "{charset:?} {name}"
            );
        }
    }
}

#[test]
fn find_embedded_cmap_by_name() {
    let gb1 = embedded_charset(Charset::Gb1);
    let found = find_embedded_cmap(gb1, "GBK-EUC-H").unwrap();
    assert_eq!(found.name(), "GBK-EUC-H");
    assert_eq!(found.index(), 4);
    assert_eq!(found.word_count(), 4071);
    assert_eq!(found.word_map_type(), CMapType::Range);
    // Bytes do as well as a string.
    assert!(std::ptr::eq(
        find_embedded_cmap(gb1, b"GBK-EUC-H").unwrap(),
        found
    ));
    // A name is found in its own collection only.
    assert!(find_embedded_cmap(embedded_charset(Charset::Japan1), "GBK-EUC-H").is_none());
    assert!(find_embedded_cmap(gb1, "90ms-RKSJ-H").is_none());
    // Every record is found under its name, and names are not repeated.
    for charset in Charset::ALL {
        let cmaps = embedded_charset(charset);
        for (index, cmap) in cmaps.iter().enumerate() {
            let found = find_embedded_cmap(cmaps, cmap.name()).unwrap();
            assert_eq!(found.index(), index, "{}", cmap.name());
            assert_eq!(cmap.charset(), charset);
        }
    }
    assert_eq!(cmaps::GB1_CMAPS.len(), 14);
    assert_eq!(cmaps::CNS1_CMAPS.len(), 14);
    assert_eq!(cmaps::JAPAN1_CMAPS.len(), 20);
    assert_eq!(cmaps::KOREA1_CMAPS.len(), 11);
}

#[test]
fn use_chains() {
    let gb1 = embedded_charset(Charset::Gb1);
    let next = |name: &str| cmap(Charset::Gb1, name).find_next_cmap().map(CMap::name);
    assert_eq!(next("GBK-EUC-H"), None);
    assert_eq!(next("GBK-EUC-V"), Some("GBK-EUC-H"));
    assert_eq!(next("GBKp-EUC-H"), Some("GBK-EUC-H"));
    assert_eq!(next("GBK2K-H"), Some("GBK-EUC-H"));
    assert_eq!(next("GBK2K-V"), Some("GBK2K-H"));
    assert_eq!(gb1[9].use_offset(), -1);
    assert_eq!(
        cmap(Charset::Korea1, "KSCpc-EUC-H")
            .find_next_cmap()
            .unwrap()
            .name(),
        "KSC-EUC-H"
    );
    assert_eq!(
        cmap(Charset::Korea1, "UniKS-UTF16-H")
            .find_next_cmap()
            .unwrap()
            .name(),
        "UniKS-UCS2-H"
    );

    // Every chain stays in its collection and ends.
    for charset in Charset::ALL {
        for cmap in embedded_charset(charset) {
            let mut steps = 0;
            let mut current = cmap;
            while let Some(next) = current.find_next_cmap() {
                assert_eq!(next.charset(), charset);
                assert!(next.index() < current.index(), "{}", cmap.name());
                current = next;
                steps += 1;
            }
            assert!(steps <= 2, "{}", cmap.name());
        }
    }
}

#[test]
fn char_code_from_cid_finds_first_code() {
    let gbk = cmap(Charset::Gb1, "GBK-EUC-H");
    assert_eq!(char_code_from_cid(gbk, 4559), 0xd6d0);
    assert_eq!(gbk.char_code_from_cid(4559), 0xd6d0);
    assert_eq!(char_code_from_cid(gbk, 7716), 0x20);
    assert_eq!(char_code_from_cid(gbk, 846), 0x41);
    assert_eq!(char_code_from_cid(gbk, 0), 0);
    assert_eq!(char_code_from_cid(gbk, 0xffff), 0);
    // A single map, and one that falls back on the map it uses.
    let unijis = cmap(Charset::Japan1, "UniJIS-UCS2-H");
    assert_eq!(char_code_from_cid(unijis, 843), 0x3042);
    let unijis_v = cmap(Charset::Japan1, "UniJIS-UCS2-V");
    assert_eq!(char_code_from_cid(unijis_v, 7887), 0x3001);
    assert_eq!(char_code_from_cid(unijis_v, 843), 0x3042);
    // Only the word maps are searched: the CID of a four byte code of
    // GBK2K-H has no code.
    let gbk2k = cmap(Charset::Gb1, "GBK2K-H");
    assert_eq!(cid_from_char_code(gbk2k, 0x8130_8436), 22354);
    assert_eq!(char_code_from_cid(gbk2k, 22354), 0);
}

#[test]
fn unicode_lookups() {
    // CID 0 is .notdef, U+FFFD in each table; past the end there is nothing.
    for charset in Charset::ALL {
        let table = embedded_to_unicode(charset);
        assert_eq!(unicode_from_cid(charset, 0), 0xfffd);
        assert_eq!(unicode_from_cid(charset, 1), 0x0020);
        assert_eq!(unicode_from_cid(charset, table.len() as u16), 0);
        assert_eq!(unicode_from_cid(charset, 0xffff), 0);
        let last = (table.len() - 1) as u16;
        assert_eq!(
            unicode_from_cid(charset, last),
            table.get(last as usize).unwrap()
        );
    }

    // From Unicode back to the code of an encoding.
    let gbk = cmap(Charset::Gb1, "GBK-EUC-H");
    assert_eq!(
        embedded_charcode_from_unicode(gbk, Charset::Gb1, 0x4e2d),
        Some(0xd6d0)
    );
    assert_eq!(
        embedded_charcode_from_unicode(gbk, Charset::Gb1, 0x41),
        Some(0x41)
    );
    let sjis = cmap(Charset::Japan1, "90ms-RKSJ-H");
    assert_eq!(
        embedded_charcode_from_unicode(sjis, Charset::Japan1, 0x3042),
        Some(0x82a0)
    );
    let uhc = cmap(Charset::Korea1, "KSCms-UHC-H");
    assert_eq!(
        embedded_charcode_from_unicode(uhc, Charset::Korea1, 0xac00),
        Some(0xb0a1)
    );
    let big5 = cmap(Charset::Cns1, "B5pc-H");
    assert_eq!(
        embedded_charcode_from_unicode(big5, Charset::Cns1, 0x4e00),
        Some(0xa440)
    );
    // A value no CID has, and one above 16 bits.
    assert_eq!(
        embedded_charcode_from_unicode(gbk, Charset::Gb1, 0xd800),
        None
    );
    assert_eq!(
        embedded_charcode_from_unicode(gbk, Charset::Gb1, 0x1_4e2d),
        None
    );
    // GB 2312 has no code for a character GBK added.
    let gb = cmap(Charset::Gb1, "GB-EUC-H");
    assert_eq!(
        embedded_charcode_from_unicode(gb, Charset::Gb1, 0x4e02),
        None
    );
    assert_eq!(
        embedded_charcode_from_unicode(gbk, Charset::Gb1, 0x4e02),
        Some(0x8140)
    );
}
