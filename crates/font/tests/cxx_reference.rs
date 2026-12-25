// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Compares the port with what PDFium's own C++ gives for the same input:
//! tests/data/cxx_reference.txt has one checksum for each of the cases made
//! here. tests/data/ref/build.sh says how the file is made.

mod common;

use common::{Case, Kind, Lcg, checksum, text, to_file};

/// Names of CMaps that are not embedded, or are not names of CMaps.
const ODD_NAMES: [&str; 26] = [
    "",
    "/",
    "-",
    "V",
    "H",
    "/V",
    "//V",
    "xV",
    "HV",
    "Identity",
    "Identity-H",
    "Identity-V",
    "/Identity-H",
    "Identity-X",
    "Identity\u{2212}H",
    "GBK2K-EUC-H",
    "GBK2K-EUC-V",
    "CNS-EUC-H",
    "GBK-EUC",
    "GBK-EUC-X",
    "GBK-EUCxV",
    "GBK-EUC-H ",
    "gbk-euc-h",
    "UniJIS2004-UTF16-H",
    "Adobe-Japan1-UCS2",
    "90ms-RKSJ",
];

/// A string to take apart: mostly bytes that begin or end the ranges of the
/// CMaps, some at random.
fn string(rng: &mut Lcg, bytes: &[u8]) -> Vec<u8> {
    (0..rng.next(24))
        .map(|_| {
            if bytes.is_empty() || rng.once_in(3) {
                rng.next(256) as u8
            } else {
                bytes[rng.next(bytes.len() as u32) as usize]
            }
        })
        .collect()
}

fn hex(rng: &mut Lcg, value: u32, bytes: usize) -> String {
    let value = if bytes >= 4 {
        value
    } else {
        value & ((1 << (bytes * 8)) - 1)
    };
    let digits = match rng.next(3) {
        0 => format!("{value:0w$X}", w = bytes * 2),
        _ => format!("{value:0w$x}", w = bytes * 2),
    };
    match rng.next(40) {
        // Some spoiled ones.
        0 => format!("<{digits}"),
        1 => format!("<{digits}g>"),
        2 => format!("< {digits} >"),
        3 => format!(
            "<{}\n{}>",
            &digits[..digits.len() / 2],
            &digits[digits.len() / 2..]
        ),
        4 => format!("<{}>", digits.get(1..).unwrap_or("")),
        5 => digits,
        _ => format!("<{digits}>"),
    }
}

/// Words that do not belong where they are.
const NOISE: [&str; 22] = [
    "usecmap",
    "def",
    "/CMapName",
    "/WMode 1 def",
    "/WMode <00> def",
    "/WMode 1",
    "/WMode",
    "/Ordering (Japan1) def",
    "/Ordering xxKorea1 def",
    "/Ordering xxUCS",
    "/Registry (Adobe) def",
    "/Supplement 0 def",
    "%comment\n",
    "(a (nested) string)",
    "<<",
    ">>",
    "[",
    "]",
    "endcidrange",
    "begincmap",
    "0",
    "endcodespacerange",
];

/// Deletes, changes or doubles some bytes.
fn mutate(rng: &mut Lcg, data: &mut Vec<u8>) {
    for _ in 0..=rng.next(4) {
        if data.is_empty() {
            return;
        }
        let at = rng.next(data.len() as u32) as usize;
        match rng.next(4) {
            0 => {
                let end = (at + rng.next(12) as usize).min(data.len());
                data.drain(at..end);
            }
            1 => data[at] = rng.next(256) as u8,
            2 => data[at] = b"<>[]()/% 09afAF"[rng.next(15) as usize],
            _ => {
                let end = (at + rng.next(30) as usize).min(data.len());
                let part = data[at..end].to_vec();
                data.splice(at..at, part);
            }
        }
    }
}

fn embedded_cmap(rng: &mut Lcg) -> Case {
    let mut out = String::new();
    let mut probes = Vec::new();
    let mut bytes = Vec::new();
    // Codes of two bytes are the usual ones.
    let size_of = |rng: &mut Lcg| match rng.next(12) {
        0..6 => 2,
        6..8 => 1,
        8 => 3,
        9..11 => 4,
        _ => rng.next(6) as usize,
    };
    for _ in 0..1 + rng.next(6) {
        if rng.once_in(3) {
            out += rng.pick(&NOISE);
            out += " ";
        }
        let mut entries = rng.next(6);
        match rng.next(4) {
            0 | 1 => {
                if rng.once_in(3) {
                    entries = 1;
                }
                out += &format!("{entries} begincodespacerange\n");
                for _ in 0..entries {
                    let size = size_of(rng);
                    let (mut low, mut high) = (0u32, 0u32);
                    for _ in 0..size {
                        let a = rng.next(256);
                        let b = if rng.once_in(8) {
                            rng.next(256)
                        } else {
                            a + rng.next(256 - a)
                        };
                        low = low << 8 | a;
                        high = high << 8 | b;
                        bytes.extend([a as u8, b as u8]);
                    }
                    let high_size = if rng.once_in(20) { size_of(rng) } else { size };
                    out += &format!("{} {}\n", hex(rng, low, size), hex(rng, high, high_size));
                }
                out += "endcodespacerange\n";
            }
            2 => {
                out += &format!("{entries} begincidrange\n");
                for _ in 0..entries {
                    let size = size_of(rng);
                    let low = rng.next(u32::MAX >> 1) << 1 >> (32 - 8 * size.clamp(1, 4));
                    let most = if rng.once_in(6) { 0x20000 } else { 0x100 };
                    let span = rng.next(most);
                    let high = low.wrapping_add(span);
                    let most = if rng.once_in(10) { 0x20000 } else { 0x8000 };
                    let cid = rng.next(most);
                    probes.extend([low.wrapping_sub(1), low, high, high.wrapping_add(1)]);
                    probes.push(low.wrapping_add(span / 2));
                    out += &format!("{} {} {cid}\n", hex(rng, low, size), hex(rng, high, size));
                }
                out += rng.pick(&["endcidrange\n", "endcidrange\n", "endcidchar\n", ""]);
            }
            _ => {
                out += &format!("{entries} begincidchar\n");
                for _ in 0..entries {
                    let size = size_of(rng);
                    let code = rng.next(u32::MAX >> 1) << 1 >> (32 - 8 * size.clamp(1, 4));
                    probes.extend([code.wrapping_sub(1), code, code.wrapping_add(1)]);
                    let cid = if rng.once_in(10) {
                        hex(rng, code, 2)
                    } else {
                        rng.next(0x8000).to_string()
                    };
                    out += &format!("{} {cid}\n", hex(rng, code, size));
                }
                out += rng.pick(&["endcidchar\n", "endcidchar\n", "endcidrange\n", ""]);
            }
        }
    }
    let mut data = out.into_bytes();
    if rng.once_in(4) {
        mutate(rng, &mut data);
    }
    let mut case = Case::new(Kind::EmbeddedCMap, data);
    case.limit = if rng.once_in(20) { 0x10010 } else { 0x200 };
    probes.extend([
        0, 0x20, 0x80, 0xff, 0x100, 0x8140, 0xffff, 0x10000, 0xffffff, 0x1000000,
    ]);
    probes.push(u32::MAX);
    case.probes = probes;
    case.strings = (0..6).map(|_| string(rng, &bytes)).collect();
    case
}

fn to_unicode(rng: &mut Lcg) -> Case {
    fn destination(rng: &mut Lcg) -> String {
        match rng.next(16) {
            0 => {
                let length = rng.next(5) as usize;
                let parts: Vec<String> = (0..length)
                    .map(|_| format!("{:04x}", rng.next(0x10000)))
                    .collect();
                format!("<{}>", parts.join(rng.pick(&["", " "])))
            }
            1 => format!(
                "<{:04X}{:04X}>",
                0xd800 + rng.next(0x400),
                0xdc00 + rng.next(0x400)
            ),
            2 => format!("<{:04x}>", 0xd7f0 + rng.next(0x820)),
            3 => format!("<{:04x}>", 0xff00 + rng.next(0x100)),
            4 => format!("<{:04x}{:04x}>", rng.next(0x10000), 0xff80 + rng.next(0x80)),
            5 => {
                let value = rng.next(0x10000);
                hex(rng, value, 2)
            }
            6 => rng
                .pick(&[
                    "<>",
                    "<41>",
                    "/a",
                    "<0041",
                    "0041",
                    "<004100>",
                    "[",
                    "]",
                    "endbfchar",
                ])
                .to_string(),
            _ => format!("<{:04X}>", rng.next(0x400)),
        }
    }

    let mut out = String::new();
    let mut probes = Vec::new();
    if rng.once_in(6) {
        out += "/Adobe-";
        out += rng.pick(&["Korea1", "Japan1", "CNS1", "GB1", "Identity"]);
        out += "-UCS2 usecmap\n";
    }
    for _ in 0..1 + rng.next(4) {
        if rng.once_in(4) {
            out += rng.pick(&NOISE);
            out += "\n";
        }
        let entries = rng.next(6);
        let mut count = entries.to_string();
        if rng.once_in(15) {
            count = rng
                .pick(&[
                    "",
                    "7",
                    "-1",
                    "160001",
                    "160000",
                    "4294967297",
                    "+2",
                    "- 1",
                    "1.5",
                    "x",
                ])
                .to_string();
        }
        let is_char = rng.once_in(2);
        out += &format!(
            "{count} {}\n",
            if is_char {
                "beginbfchar"
            } else {
                "beginbfrange"
            }
        );
        for _ in 0..entries {
            let size = 1 + rng.next(2) as usize;
            let mut low = rng.next(if size == 1 { 0x100 } else { 0x10000 });
            if rng.once_in(60) {
                low += 0x10000;
            }
            let low_text = if low > 0xffff {
                format!("<{low:x}>")
            } else {
                hex(rng, low, size)
            };
            if is_char {
                probes.extend([low.wrapping_sub(1), low, low + 1]);
                out += &format!("{low_text} {}\n", destination(rng));
                continue;
            }
            // Mostly within the 256 codes that differ in the last byte.
            let high = if rng.once_in(30) {
                rng.next(0x10000)
            } else {
                low + rng.next(0x100 - (low & 0xff)).min(rng.next(0x100))
            };
            probes.extend([low.wrapping_sub(1), low, low + 1, high, high + 1]);
            probes.extend([(low + high) / 2, (low & 0xffffff00) | (high & 0xff)]);
            out += &format!("{low_text} {} ", hex(rng, high, size));
            if rng.once_in(3) {
                let mut length = high.saturating_sub(low) + 1;
                if rng.once_in(20) {
                    length = rng.next(8);
                }
                out += "[";
                for _ in 0..length.min(300) {
                    out += &destination(rng);
                }
                out += if rng.once_in(30) { "}\n" } else { "]\n" };
            } else {
                out += &destination(rng);
                out += "\n";
            }
        }
        out += match (rng.next(20), is_char) {
            (0, _) => "",
            (1, is_char) => ["endbfchar\n", "endbfrange\n"][is_char as usize],
            (_, true) => "endbfchar\n",
            (_, false) => "endbfrange\n",
        };
    }
    let mut data = out.into_bytes();
    if rng.once_in(4) {
        mutate(rng, &mut data);
    }
    let mut case = Case::new(Kind::ToUnicode, data);
    case.limit = if rng.once_in(20) { 0x10110 } else { 0x410 };
    probes.extend([
        0xd800,
        0xffff,
        0x10000,
        0x20676,
        0x80000000,
        0x80000001,
        u32::MAX,
    ]);
    case.probes = probes;
    case
}

/// All cases, in the order of the reference file.
fn cases() -> Vec<Case> {
    let mut cases = vec![
        Case::new(Kind::Cid2Unicode, []),
        Case::new(Kind::Encodings, []),
    ];
    let mut rng = Lcg(1);

    let embedded = cmaps::Charset::ALL.into_iter().flat_map(|charset| {
        cmaps::embedded_charset(charset)
            .iter()
            .map(|cmap| cmap.name())
    });
    for name in embedded.chain(ODD_NAMES) {
        let mut case = Case::new(Kind::PredefinedCMap, name);
        case.limit = 0x10010;
        case.probes = vec![
            0, 0x20, 0x7f, 0x80, 0x81, 0xa0, 0xa1, 0xfe, 0xff, 0x100, 0x8140,
        ];
        case.probes.extend([0x10000, 0x12345678, u32::MAX]);
        // Codes above 0xFFFF, where the CMaps have some.
        for _ in 0..400 {
            let high = [
                0x8130 + rng.next(0x500),
                0x8ea1 + rng.next(8),
                0xd840 + rng.next(0x40),
            ];
            case.probes
                .push(high[rng.next(3) as usize] << 16 | rng.next(0x10000));
        }
        let bytes = [
            0x20, 0x7e, 0x80, 0x81, 0x87, 0x88, 0x8e, 0x9f, 0xa0, 0xa1, 0xdf, 0xe0,
        ];
        case.strings = (0..20).map(|_| string(&mut rng, &bytes)).collect();
        case.strings
            .extend([Vec::new(), vec![0xfc], vec![0xfd], vec![0xfe], vec![0xff]]);
        cases.push(case);
    }

    for ordering in [
        "", "GB1", "CNS1", "Japan1", "Korea1", "UCS", "Identity", "japan1", "GB1 ",
    ] {
        cases.push(Case::new(Kind::Ordering, ordering));
    }

    for encoding in 0..9u8 {
        cases.push(Case::new(Kind::Realize, [encoding]));
        for _ in 0..20 {
            let mut data = vec![encoding];
            for _ in 0..rng.next(12) {
                data.push(rng.next(256) as u8);
                data.extend((rng.next(0x10000) as u16).to_le_bytes());
            }
            cases.push(Case::new(Kind::Realize, data));
        }
    }

    // Another seed, and more cases, to look further than the reference file.
    let number = |name: &str, default| {
        std::env::var(name).map_or(default, |value| value.parse::<u32>().unwrap())
    };
    rng.0 ^= number("FONT_CASES_SEED", 0) as u64;
    let count = number("FONT_CASES_COUNT", 2000);
    cases.extend((0..count).map(|_| embedded_cmap(&mut rng)));
    cases.extend((0..count).map(|_| to_unicode(&mut rng)));
    cases
}

#[test]
fn matches_cxx_reference() {
    compare(include_str!("data/cxx_reference.txt"));
}

/// As the test before, with the output of the driver in the file named by
/// `FONT_CASES_REFERENCE`, for the seed and number of cases that the file of
/// cases was written with.
#[test]
#[ignore = "needs the output of tests/data/ref/driver.cpp"]
fn matches_driver_output() {
    let path = std::env::var_os("FONT_CASES_REFERENCE").expect("FONT_CASES_REFERENCE is not set");
    compare(&std::fs::read_to_string(path).unwrap());
}

fn compare(reference: &str) {
    let expected: Vec<u64> = reference
        .lines()
        .map(|line| u64::from_str_radix(line, 16).unwrap())
        .collect();
    let cases = cases();
    assert_eq!(cases.len(), expected.len());
    let different: Vec<usize> = (0..cases.len())
        .filter(|&i| checksum(&cases[i]) != expected[i])
        .collect();
    if let Some(&first) = different.first() {
        let case = &cases[first];
        panic!(
            "{} of {} cases differ: {different:?}\nthe first, {:?}:\n{}\n{}",
            different.len(),
            cases.len(),
            case.kind,
            String::from_utf8_lossy(&case.data),
            text(case).chars().take(4000).collect::<String>()
        );
    }
}

/// Writes the cases for the driver to the file named by `FONT_CASES_OUT`.
#[test]
#[ignore = "makes the input for tests/data/ref/driver.cpp"]
fn write_cases() {
    let path = std::env::var_os("FONT_CASES_OUT").expect("FONT_CASES_OUT is not set");
    std::fs::write(path, to_file(&cases())).unwrap();
}

/// The cases are of use only if enough of them are read to some effect.
#[test]
fn cases_are_not_trivial() {
    let cases = cases();
    let of_kind = |kind| cases.iter().filter(move |case| case.kind == kind);
    let schemes: Vec<_> = of_kind(Kind::EmbeddedCMap)
        .map(|case| fpdf_font::CMap::from_embedded_data(&case.data).get_coding_scheme())
        .collect();
    for scheme in [
        fpdf_font::CodingScheme::OneByte,
        fpdf_font::CodingScheme::TwoBytes,
        fpdf_font::CodingScheme::MixedFourBytes,
    ] {
        let count = schemes.iter().filter(|&&s| s == scheme).count();
        assert!(count > 100, "{scheme:?}: {count}");
    }
    let mapped = of_kind(Kind::ToUnicode)
        .filter(|case| {
            fpdf_font::ToUnicodeMap::from_data(&case.data)
                .charcodes()
                .next()
                .is_some()
        })
        .count();
    assert!(mapped > 1000, "{mapped}");
}
