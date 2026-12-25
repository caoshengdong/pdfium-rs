// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Whole JBIG2 streams through `Jbig2Decoder`, the way image loading calls
//! it.
//!
//! The streams in `tests/data` are the data of the images with the
//! `JBIG2Decode` filter (and their `JBIG2Globals`) in the PDFs of PDFium's
//! `testing/resources`, pulled out with `tests/data/extract.py`. The sizes
//! are the ones the PDFs declare for the images.
//!
//! PDFium has an embedder test for one of them (`jbig2_embeddertest.cpp`,
//! bug_631912.pdf), which renders the page; that needs the renderer. Here the
//! checksums are of the decoded bitmaps. Those of the first seven streams
//! were recorded after the bitmaps were found equal, pixel for pixel, to what
//! `jbig2dec` 0.20 makes of the same streams (`jbig2dec -e`, cut to the
//! declared size); set `JBIG2_DUMP_DIR` to get the bitmaps as PBM files and
//! compare again.

use jbig2::{DocumentContext, FxCodecStatus, Jbig2Context, Jbig2Decoder};

struct Case {
    name: &'static str,
    has_globals: bool,
    width: u32,
    height: u32,
    /// FNV-1a of the bitmap as the decoder leaves it; `None` for a stream
    /// that must be refused.
    checksum: Option<u64>,
    /// How many pixels are black, as a plausibility check.
    black: u64,
}

const CASES: &[Case] = &[
    // A symbol dictionary in the globals, a text region on the page.
    Case {
        name: "bug_1087",
        has_globals: true,
        width: 548,
        height: 238,
        checksum: Some(0x1b937ed8dd2605bd),
        black: 211,
    },
    Case {
        name: "bug_631912",
        has_globals: true,
        width: 1152,
        height: 720,
        checksum: Some(0x5681be55777b371d),
        black: 630,
    },
    // A generic region of 3562 by 851 on a page that is declared smaller.
    Case {
        name: "bug_674771",
        has_globals: false,
        width: 400,
        height: 400,
        checksum: Some(0x2cf05b63bdd3dd85),
        black: 160000,
    },
    // The same with a symbol dictionary in the globals that nothing uses.
    Case {
        name: "bug_1236",
        has_globals: true,
        width: 400,
        height: 400,
        checksum: Some(0x2cf05b63bdd3dd85),
        black: 160000,
    },
    // The same on a page that is declared larger.
    Case {
        name: "bug_1478366",
        has_globals: false,
        width: 4000,
        height: 4000,
        checksum: Some(0xc612d31f2f70001e),
        black: 3031262,
    },
    // Generic regions drawn over each other with every combination operator.
    Case {
        name: "composite-and-xnor",
        has_globals: false,
        width: 399,
        height: 400,
        checksum: Some(0xd98da50391547470),
        black: 10950,
    },
    Case {
        name: "composite-or-xor-replace",
        has_globals: false,
        width: 399,
        height: 400,
        checksum: Some(0x6819193609eeda3c),
        black: 10950,
    },
    // A page information segment that says it has no data, so that what
    // follows is read out of its fields: a generic region that sets a pixel.
    // `jbig2dec` refuses this stream, so there was nothing to compare with.
    Case {
        name: "bug_867501",
        has_globals: false,
        width: 1,
        height: 3,
        checksum: Some(0x2c7725b79e2da069),
        black: 1,
    },
    // Damaged streams that are refused.
    Case {
        name: "bug_527174",
        has_globals: true,
        width: 1,
        height: 1,
        checksum: None,
        black: 0,
    },
    Case {
        name: "bug_963885",
        has_globals: false,
        width: 255,
        height: 65536,
        checksum: None,
        black: 0,
    },
];

fn read(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn fnv1a(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Decodes the way `CPDF_DIB` does. Returns the status and the bitmap: rows
/// of `pitch` bytes, 0 for black.
fn decode(
    case: &Case,
    document_context: &mut DocumentContext,
    src_key: u64,
    global_key: u64,
) -> (FxCodecStatus, Vec<u8>, u32) {
    let src = read(&format!("{}.jb2", case.name));
    let globals = if case.has_globals {
        read(&format!("{}.globals.jb2", case.name))
    } else {
        Vec::new()
    };
    // The pitch of a 1 bit per pixel bitmap.
    let pitch = case.width.div_ceil(32) * 4;
    // Not zeros: the decoder must not rely on what is in the buffer.
    let mut dest = vec![0x5au8; (pitch * case.height) as usize];
    let mut context = Jbig2Context::new();
    let status = Jbig2Decoder::start_decode(
        &mut context,
        document_context,
        case.width,
        case.height,
        &src,
        src_key,
        &globals,
        global_key,
        &mut dest,
        pitch,
        false,
    );
    assert_eq!(Jbig2Decoder::continue_decode(&mut context), status);
    (status, dest, pitch)
}

fn count_black(case: &Case, dest: &[u8], pitch: u32) -> u64 {
    let mut black = 0;
    for y in 0..case.height {
        let row = &dest[(y * pitch) as usize..];
        for x in 0..case.width {
            if row[(x / 8) as usize] & (0x80 >> (x % 8)) == 0 {
                black += 1;
            }
        }
    }
    black
}

fn dump_pbm(case: &Case, dest: &[u8], pitch: u32) {
    let Some(dir) = std::env::var_os("JBIG2_DUMP_DIR") else {
        return;
    };
    let mut out = format!("P4\n{} {}\n", case.width, case.height).into_bytes();
    let row_bytes = case.width.div_ceil(8) as usize;
    for y in 0..case.height {
        let row = &dest[(y * pitch) as usize..][..row_bytes];
        // PBM has 1 for black, and nothing in the bits after the last pixel.
        let mut row: Vec<u8> = row.iter().map(|byte| !byte).collect();
        if !case.width.is_multiple_of(8) {
            row[row_bytes - 1] &= 0xffu8 << (8 - case.width % 8);
        }
        out.extend(row);
    }
    let path = std::path::Path::new(&dir).join(format!("{}.pbm", case.name));
    std::fs::write(path, out).expect("dump directory must be writable");
}

#[test]
fn streams_from_pdfium_test_files() {
    let mut wrong = Vec::new();
    for case in CASES {
        let mut document_context = DocumentContext::new();
        let (status, dest, pitch) = decode(case, &mut document_context, 1, 2);
        match case.checksum {
            Some(checksum) => {
                if status != FxCodecStatus::DecodeFinished {
                    wrong.push(format!("{}: {status:?}", case.name));
                    continue;
                }
                dump_pbm(case, &dest, pitch);
                let got = (fnv1a(&dest), count_black(case, &dest, pitch));
                if got != (checksum, case.black) {
                    wrong.push(format!(
                        "{}: checksum {:#018x}, black {}",
                        case.name, got.0, got.1
                    ));
                }
            }
            None => {
                if status != FxCodecStatus::Error {
                    wrong.push(format!(
                        "{}: {status:?}, checksum {:#018x}, black {}",
                        case.name,
                        fnv1a(&dest),
                        count_black(case, &dest, pitch)
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn symbol_dict_cache_gives_the_same_page() {
    // A second page with the same globals takes the symbol dictionary from
    // the document's cache. It must come out the same, and so must a decode
    // with keys of 0, which is not looked up in the cache.
    for name in ["bug_1087", "bug_631912", "bug_1236"] {
        let case = CASES.iter().find(|case| case.name == name).expect("a case");
        let mut document_context = DocumentContext::new();
        assert!(document_context.get_symbol_dict_cache().is_empty());
        let (status, first, _) = decode(case, &mut document_context, 10, 20);
        assert_eq!(status, FxCodecStatus::DecodeFinished);
        assert_eq!(document_context.get_symbol_dict_cache().len(), 1);
        let (status, second, _) = decode(case, &mut document_context, 11, 20);
        assert_eq!(status, FxCodecStatus::DecodeFinished);
        assert_eq!(document_context.get_symbol_dict_cache().len(), 1);
        assert_eq!(first, second, "{name}");

        // Other globals: a second entry, and with a third the oldest goes.
        for (global_key, entries) in [(21, 2), (22, 2), (20, 2)] {
            let (status, other, _) = decode(case, &mut document_context, 12, global_key);
            assert_eq!(status, FxCodecStatus::DecodeFinished);
            assert_eq!(document_context.get_symbol_dict_cache().len(), entries);
            assert_eq!(first, other, "{name}");
        }

        let mut document_context = DocumentContext::new();
        let (status, uncached, _) = decode(case, &mut document_context, 0, 0);
        assert_eq!(status, FxCodecStatus::DecodeFinished);
        // It is still put into the cache, as in PDFium, but never found.
        assert_eq!(document_context.get_symbol_dict_cache().len(), 1);
        let (status, again, _) = decode(case, &mut document_context, 0, 0);
        assert_eq!(status, FxCodecStatus::DecodeFinished);
        assert_eq!(document_context.get_symbol_dict_cache().len(), 2);
        assert_eq!(first, uncached, "{name}");
        assert_eq!(first, again, "{name}");
    }
}

#[test]
fn destination_that_does_not_fit() {
    let case = &CASES[0];
    let src = read("bug_1087.jb2");
    let globals = read("bug_1087.globals.jb2");
    let pitch = case.width.div_ceil(32) * 4;
    let mut document_context = DocumentContext::new();
    let mut context = Jbig2Context::new();
    // A buffer that is too short, a pitch that is not a multiple of 4, and a
    // size that overflows: PDFium stops the program or fails; all fail here.
    let mut short = vec![0u8; (pitch * case.height) as usize - 1];
    for (width, height, pitch, dest) in [
        (case.width, case.height, pitch, &mut short[..]),
        (
            case.width,
            case.height,
            pitch + 1,
            &mut vec![0u8; ((pitch + 1) * case.height) as usize][..],
        ),
        (case.width, u32::MAX, pitch, &mut vec![0u8; 1000][..]),
        (0, 0, 0, &mut [][..]),
    ] {
        let status = Jbig2Decoder::start_decode(
            &mut context,
            &mut document_context,
            width,
            height,
            &src,
            1,
            &globals,
            2,
            dest,
            pitch,
            false,
        );
        assert_eq!(status, FxCodecStatus::Error);
        assert_eq!(
            Jbig2Decoder::continue_decode(&mut context),
            FxCodecStatus::Error
        );
    }
}

#[test]
fn large_regions_can_be_rejected() {
    // The flag the fuzzer sets: no region of more than 4096 pixels a side.
    // The regions of the test files are smaller, and decode as without it.
    for name in ["bug_1087", "composite-and-xnor", "bug_674771"] {
        let case = CASES.iter().find(|case| case.name == name).expect("a case");
        let src = read(&format!("{name}.jb2"));
        let globals = if case.has_globals {
            read(&format!("{name}.globals.jb2"))
        } else {
            Vec::new()
        };
        assert_eq!(
            decode_damaged(&src, &globals, case.width, case.height, true),
            FxCodecStatus::DecodeFinished,
            "{name}"
        );
    }

    // The generic region of bug_674771 is 3562 (0x0dea) pixels wide; made
    // 4586 (0x11ea) wide, it is refused with the flag and not without it.
    let mut src = read("bug_674771.jb2");
    assert_eq!(src[41..45], [0x00, 0x00, 0x0d, 0xea]);
    src[43] = 0x11;
    assert_eq!(
        decode_damaged(&src, &[], 400, 400, true),
        FxCodecStatus::Error
    );
    assert_eq!(
        decode_damaged(&src, &[], 400, 400, false),
        FxCodecStatus::DecodeFinished
    );
}

/// Decodes damaged data; whatever comes out, it must come out.
fn decode_damaged(
    src: &[u8],
    globals: &[u8],
    width: u32,
    height: u32,
    reject_large: bool,
) -> FxCodecStatus {
    let pitch = width.div_ceil(32) * 4;
    let mut dest = vec![0u8; (pitch * height) as usize];
    let mut context = Jbig2Context::new();
    let status = Jbig2Decoder::start_decode(
        &mut context,
        &mut DocumentContext::new(),
        width,
        height,
        src,
        0,
        globals,
        0,
        &mut dest,
        pitch,
        reject_large,
    );
    assert!(matches!(
        status,
        FxCodecStatus::DecodeFinished | FxCodecStatus::Error
    ));
    status
}

#[test]
fn truncated_streams() {
    // Every stream cut off at every length, and its globals likewise.
    let mut decoded = 0;
    let mut refused = 0;
    for case in CASES {
        let src = read(&format!("{}.jb2", case.name));
        let globals = if case.has_globals {
            read(&format!("{}.globals.jb2", case.name))
        } else {
            Vec::new()
        };
        // Small pages will do: what is drawn outside is cut off.
        let (width, height) = (case.width.min(600), case.height.min(400));
        let mut count = |status| match status {
            FxCodecStatus::DecodeFinished => decoded += 1,
            _ => refused += 1,
        };
        for len in 0..src.len() {
            count(decode_damaged(&src[..len], &globals, width, height, false));
        }
        for len in 0..globals.len() {
            count(decode_damaged(&src, &globals[..len], width, height, false));
        }
    }
    // Both happen: a stream cut between segments is a shorter stream.
    assert!(
        decoded > 100 && refused > 100,
        "{decoded} decoded, {refused} refused"
    );
}

#[test]
fn mutated_streams() {
    // Every byte of every stream and of its globals changed in three ways,
    // with the limit on region sizes that PDFium's fuzzer sets, and once
    // without it.
    let mut decoded = 0;
    let mut refused = 0;
    for case in CASES {
        let src = read(&format!("{}.jb2", case.name));
        let globals = if case.has_globals {
            read(&format!("{}.globals.jb2", case.name))
        } else {
            Vec::new()
        };
        let (width, height) = (case.width.min(600), case.height.min(400));
        let mut count = |status| match status {
            FxCodecStatus::DecodeFinished => decoded += 1,
            _ => refused += 1,
        };
        for target in 0..2 {
            let len = if target == 0 {
                src.len()
            } else {
                globals.len()
            };
            // The long stream that is refused at its first segment: its
            // start will do.
            for i in 0..len.min(400) {
                // The number of new symbols of a dictionary, which costs the
                // most time when it is wrong: a second or so each. The other
                // two streams with globals cover it.
                if case.name == "bug_1236" && target == 1 && (25..29).contains(&i) {
                    continue;
                }
                for change in 0..3 {
                    let mut src = src.clone();
                    let mut globals = globals.clone();
                    let byte = if target == 0 {
                        &mut src[i]
                    } else {
                        &mut globals[i]
                    };
                    match change {
                        0 => *byte = 0xff,
                        1 => *byte ^= 0x01,
                        _ => *byte ^= 0x80,
                    }
                    count(decode_damaged(&src, &globals, width, height, change != 2));
                }
            }
        }
    }
    assert!(
        decoded > 1000 && refused > 1000,
        "{decoded} decoded, {refused} refused"
    );
}
