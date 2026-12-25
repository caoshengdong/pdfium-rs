// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! `AdobeCmykToStandardRgb` and `AdobeCmykToStandardRgbF` against the values
//! of PDFium's own `cfx_cmyk_to_srgb.cpp`, compiled unedited by
//! `tests/data/cmyk/ref/build.sh`, which also wrote the files compared with
//! here.

use fxge::dib::cmyk_to_srgb::{adobe_cmyk_to_standard_rgb, adobe_cmyk_to_standard_rgb_f};

/// `kGrid` of `tests/data/cmyk/ref/driver.cpp`.
const GRID: [u8; 20] = [
    0, 1, 15, 16, 17, 31, 32, 33, 64, 95, 96, 111, 112, 127, 128, 143, 144, 223, 254, 255,
];

fn data(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/data/cmyk/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The digest `driver digest <step>` prints.
fn digest(step: usize) -> u64 {
    let mut values: Vec<u8> = (0..255).step_by(step).map(|v| v as u8).collect();
    values.push(255);
    let mut hash = 0xcbf29ce484222325u64;
    for &c in &values {
        for &m in &values {
            for &y in &values {
                for &k in &values {
                    let rgb = adobe_cmyk_to_standard_rgb(c, m, y, k);
                    for v in [rgb.red, rgb.green, rgb.blue] {
                        hash = (hash ^ u64::from(v)).wrapping_mul(0x100000001b3);
                    }
                }
            }
        }
    }
    hash
}

fn expected_digest(step: usize) -> u64 {
    let text = String::from_utf8(data("digests.txt")).unwrap();
    for line in text.lines() {
        if line.starts_with('#') {
            continue;
        }
        let mut words = line.split_whitespace();
        if words.next().and_then(|w| w.parse::<usize>().ok()) == Some(step) {
            return u64::from_str_radix(words.next().unwrap(), 16).unwrap();
        }
    }
    panic!("no digest for step {step}");
}

#[test]
fn grid_matches_pdfium() {
    let expected = data("grid.bin");
    assert_eq!(GRID.len().pow(4) * 3, expected.len());
    let mut at = 0;
    let mut cases = 0;
    for c in GRID {
        for m in GRID {
            for y in GRID {
                for k in GRID {
                    let rgb = adobe_cmyk_to_standard_rgb(c, m, y, k);
                    assert_eq!(
                        &expected[at..at + 3],
                        &[rgb.red, rgb.green, rgb.blue],
                        "cmyk {c} {m} {y} {k}"
                    );
                    at += 3;
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(160_000, cases);
}

#[test]
fn floats_match_pdfium() {
    let expected = data("floats.bin");
    assert_eq!(4000 * 28, expected.len());
    let float = |record: &[u8], n: usize| {
        f32::from_bits(u32::from_le_bytes(
            record[n * 4..n * 4 + 4].try_into().unwrap(),
        ))
    };
    let mut cases = 0;
    for record in expected.as_chunks::<28>().0 {
        let (c, m, y, k) = (
            float(record, 0),
            float(record, 1),
            float(record, 2),
            float(record, 3),
        );
        let rgb = adobe_cmyk_to_standard_rgb_f(c, m, y, k);
        // Bit for bit.
        assert_eq!(
            float(record, 4).to_bits(),
            rgb.red.to_bits(),
            "cmyk {c} {m} {y} {k}"
        );
        assert_eq!(
            float(record, 5).to_bits(),
            rgb.green.to_bits(),
            "cmyk {c} {m} {y} {k}"
        );
        assert_eq!(
            float(record, 6).to_bits(),
            rgb.blue.to_bits(),
            "cmyk {c} {m} {y} {k}"
        );
        cases += 1;
    }
    assert_eq!(4000, cases);
}

/// Every c, m, y, k in steps of 5, and 255: 53^4 = 7,890,481 colours.
#[test]
fn steps_of_five_match_pdfium() {
    assert_eq!(expected_digest(5), digest(5));
}

/// All 2^32 colours. It takes a minute or two, so it is not run by default:
/// `cargo test -p pdfium-rs-fxge --test cmyk_reference -- --ignored`.
#[test]
#[ignore = "all 2^32 colours; slow"]
fn every_colour_matches_pdfium() {
    assert_eq!(expected_digest(1), digest(1));
}
