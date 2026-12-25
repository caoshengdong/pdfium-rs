// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Compares the port of the scanline compositor with PDFium's own.
//!
//! PDFium's unit tests of the compositor cover BGRA onto BGRA and little
//! else, so the reference was made from its C++:
//! `tests/data/compositor/ref/driver.cpp`, built by
//! `tests/data/compositor/ref/build.sh` from the unedited sources of PDFium
//! (`cfx_scanlinecompositor.cpp`, `blend.cpp`, `cfx_scanlinecompositor_hwy.cpp`
//! with Highway's scalar target), ran the cases of
//! `tests/data/compositor/cases.txt` on the bytes of
//! `tests/data/compositor/pool.bin` (both written by
//! `tests/data/compositor/ref/gen_cases.py`, which describes them) and wrote
//! `tests/data/compositor/expected.bin`. This test runs the same cases
//! through the port and wants the same bytes: what `init` returned, and the
//! whole destination scanline after the line was composited, with the bytes
//! behind the row that must not change.
//!
//! The cases: every pair of formats `Init` takes, with both byte orders, all
//! 16 blend modes, with and without clip, through the four entry points;
//! default and given palettes; mask colours with the alphas 0, 1, 127, 128,
//! 254, 255 and others; widths from 0 to 300 and 1bpp sources that start
//! inside a byte.

use fxge::dib::fx_dib::{BlendMode, DibFormat};
use fxge::dib::scanline_compositor::ScanlineCompositor;

const CASES: &str = include_str!("data/compositor/cases.txt");
const POOL: &[u8] = include_bytes!("data/compositor/pool.bin");
const EXPECTED: &[u8] = include_bytes!("data/compositor/expected.bin");

fn format(name: &str) -> DibFormat {
    match name {
        "invalid" => DibFormat::Invalid,
        "rgb1" => DibFormat::Rgb1bpp,
        "rgb8" => DibFormat::Rgb8bpp,
        "bgr" => DibFormat::Bgr,
        "bgrx" => DibFormat::Bgrx,
        "mask1" => DibFormat::Mask1bpp,
        "mask8" => DibFormat::Mask8bpp,
        "bgra" => DibFormat::Bgra,
        _ => panic!("unknown format {name}"),
    }
}

/// The fields of a case after its kind, one after the other.
struct Fields<'a> {
    line: &'a str,
    words: std::str::SplitAsciiWhitespace<'a>,
}

impl<'a> Fields<'a> {
    fn word(&mut self) -> &'a str {
        self.words
            .next()
            .unwrap_or_else(|| panic!("short case: {}", self.line))
    }

    fn number<T: std::str::FromStr>(&mut self) -> T {
        let word = self.word();
        word.parse()
            .unwrap_or_else(|_| panic!("bad number {word} in case: {}", self.line))
    }

    fn format(&mut self) -> DibFormat {
        format(self.word())
    }
}

/// What the driver recorded, read from the front.
struct Expected {
    at: usize,
}

impl Expected {
    fn take(&mut self, len: usize, line: &str) -> &'static [u8] {
        let bytes = EXPECTED
            .get(self.at..self.at + len)
            .unwrap_or_else(|| panic!("expected.bin ends before case: {line}"));
        self.at += len;
        bytes
    }
}

/// The first byte at which two scanlines differ, for the message.
fn first_difference(got: &[u8], want: &[u8]) -> String {
    match got.iter().zip(want).position(|(a, b)| a != b) {
        Some(at) => format!("byte {at}: port {} reference {}", got[at], want[at]),
        None => "lengths differ".to_string(),
    }
}

/// A count of cases for every entry point, so that a file that lost its
/// cases does not pass.
#[derive(Default)]
struct Counts {
    init: usize,
    rgb: usize,
    pal: usize,
    byte_mask: usize,
    bit_mask: usize,
}

#[test]
fn compositor_matches_pdfium() {
    let mut expected = Expected { at: 0 };
    let mut counts = Counts::default();
    let mut failures = Vec::new();

    for line in CASES.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = Fields {
            line,
            words: line.split_ascii_whitespace(),
        };
        let kind = fields.word();
        let dest_format = fields.format();
        let src_format = fields.format();

        if kind == "init" {
            let order: u8 = fields.number();
            let mut compositor = ScanlineCompositor::new();
            let ok = compositor.init(
                dest_format,
                src_format,
                &[],
                0,
                BlendMode::Normal,
                order != 0,
            );
            if [u8::from(ok)] != expected.take(1, line) {
                failures.push(format!("{line}\n    init returned {ok}"));
            }
            counts.init += 1;
            continue;
        }
        assert_eq!(kind, "line", "unknown kind of case: {line}");

        let blend: usize = fields.number();
        let order: u8 = fields.number();
        let width: i32 = fields.number();
        let src_left: i32 = fields.number();
        let mask_color = u32::from_str_radix(fields.word(), 16).expect("mask colour");
        let pal_off: i64 = fields.number();
        let dest_off: usize = fields.number();
        let dest_len: usize = fields.number();
        let src_off: usize = fields.number();
        let src_len: usize = fields.number();
        let clip_off: usize = fields.number();
        let clip_len: usize = fields.number();

        let palette: Vec<u32> = match usize::try_from(pal_off) {
            Err(_) => Vec::new(),
            Ok(pal_off) => {
                let entries = if src_format == DibFormat::Rgb1bpp {
                    2
                } else {
                    256
                };
                POOL[pal_off..pal_off + entries * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|bytes| u32::from_le_bytes(*bytes))
                    .collect()
            }
        };

        let mut compositor = ScanlineCompositor::new();
        let ok = compositor.init(
            dest_format,
            src_format,
            &palette,
            mask_color,
            BlendMode::ALL[blend],
            order != 0,
        );
        if [u8::from(ok)] != expected.take(1, line) {
            failures.push(format!("{line}\n    init returned {ok}"));
            continue;
        }
        if !ok {
            continue;
        }

        let mut dest = POOL[dest_off..dest_off + dest_len].to_vec();
        let src = &POOL[src_off..src_off + src_len];
        // No clip is `None` for the port; the driver passes the empty span.
        let clip = (clip_len != 0).then(|| &POOL[clip_off..clip_off + clip_len]);

        match src_format {
            DibFormat::Bgr | DibFormat::Bgrx | DibFormat::Bgra => {
                compositor.composite_rgb_bitmap_line(&mut dest, src, width, clip);
                counts.rgb += 1;
            }
            DibFormat::Rgb1bpp | DibFormat::Rgb8bpp => {
                compositor.composite_pal_bitmap_line(&mut dest, src, src_left, width, clip);
                counts.pal += 1;
            }
            DibFormat::Mask8bpp => {
                compositor.composite_byte_mask_line(&mut dest, src, width, clip);
                counts.byte_mask += 1;
            }
            DibFormat::Mask1bpp => {
                compositor.composite_bit_mask_line(&mut dest, src, src_left, width, clip);
                counts.bit_mask += 1;
            }
            DibFormat::Invalid => panic!("no entry point for the source format: {line}"),
        }

        let want = expected.take(dest_len, line);
        if dest != want {
            failures.push(format!("{line}\n    {}", first_difference(&dest, want)));
        }
    }

    assert_eq!(
        expected.at,
        EXPECTED.len(),
        "expected.bin has more than the cases ask for"
    );
    assert_eq!(128, counts.init);
    assert!(counts.rgb > 1500, "{} bitmap cases", counts.rgb);
    assert!(counts.pal > 1000, "{} palette cases", counts.pal);
    assert!(
        counts.byte_mask > 1500,
        "{} byte mask cases",
        counts.byte_mask
    );
    assert!(counts.bit_mask > 1500, "{} bit mask cases", counts.bit_mask);
    assert!(
        failures.is_empty(),
        "{} of {} cases differ from PDFium; the first of them:\n{}",
        failures.len(),
        counts.init + counts.rgb + counts.pal + counts.byte_mask + counts.bit_mask,
        failures
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// The clip of a case may be given as an empty slice instead of `None`: the
/// original has one way to say "no clip", the empty span.
#[test]
fn empty_clip_is_no_clip() {
    let dest_before: Vec<u8> = POOL[100..164].to_vec();
    let src = &POOL[1000..1064];
    for (dest_format, src_format) in [
        (DibFormat::Bgra, DibFormat::Bgra),
        (DibFormat::Bgr, DibFormat::Bgrx),
        (DibFormat::Rgb8bpp, DibFormat::Rgb8bpp),
        (DibFormat::Bgrx, DibFormat::Mask8bpp),
        (DibFormat::Mask8bpp, DibFormat::Mask1bpp),
    ] {
        for blend in [BlendMode::Normal, BlendMode::Overlay, BlendMode::Hue] {
            let mut compositor = ScanlineCompositor::new();
            assert!(compositor.init(dest_format, src_format, &[], 0xc0336699, blend, false));
            let mut with_none = dest_before.clone();
            let mut with_empty = dest_before.clone();
            let composite = |dest: &mut [u8], clip: Option<&[u8]>| match src_format {
                DibFormat::Bgra | DibFormat::Bgrx => {
                    compositor.composite_rgb_bitmap_line(dest, src, 16, clip);
                }
                DibFormat::Rgb8bpp => compositor.composite_pal_bitmap_line(dest, src, 0, 16, clip),
                DibFormat::Mask8bpp => compositor.composite_byte_mask_line(dest, src, 16, clip),
                _ => compositor.composite_bit_mask_line(dest, src, 3, 16, clip),
            };
            composite(&mut with_none, None);
            composite(&mut with_empty, Some(&[]));
            assert_eq!(
                with_none, with_empty,
                "{dest_format:?} {src_format:?} {blend:?}"
            );
            // And the row did something. (A non-separable mode keeps a gray
            // backdrop as it is.)
            if blend == BlendMode::Normal {
                assert_ne!(with_none, dest_before, "{dest_format:?} {src_format:?}");
            }
        }
    }
}

/// Scanlines shorter than the width: the row stops with the shortest, and
/// neither reads nor writes past any of them. (The original reads and writes
/// `width` pixels whatever it was given, or traps.)
#[test]
fn short_scanlines_are_composited_as_far_as_they_go() {
    const FORMATS: [DibFormat; 5] = [
        DibFormat::Rgb8bpp,
        DibFormat::Mask8bpp,
        DibFormat::Bgr,
        DibFormat::Bgrx,
        DibFormat::Bgra,
    ];
    const SOURCES: [DibFormat; 7] = [
        DibFormat::Bgr,
        DibFormat::Bgrx,
        DibFormat::Bgra,
        DibFormat::Rgb1bpp,
        DibFormat::Rgb8bpp,
        DibFormat::Mask8bpp,
        DibFormat::Mask1bpp,
    ];
    let mut rows = 0;
    for dest_format in FORMATS {
        for src_format in SOURCES {
            for order in [false, true] {
                for blend in [
                    BlendMode::Normal,
                    BlendMode::Multiply,
                    BlendMode::Saturation,
                ] {
                    let mut compositor = ScanlineCompositor::new();
                    if !compositor.init(dest_format, src_format, &[], 0x80ff8040, blend, order) {
                        continue;
                    }
                    // Lengths that end inside a pixel as well as between two.
                    for (dest_len, src_len, clip_len) in [
                        (0, 40, 40),
                        (7, 40, 40),
                        (40, 0, 40),
                        (40, 5, 40),
                        (40, 40, 3),
                        (2, 1, 1),
                    ] {
                        let whole: Vec<u8> = POOL[500..540].to_vec();
                        let mut dest = whole.clone();
                        let src = &POOL[2000..2000 + src_len];
                        for clip in [None, Some(&POOL[3000..3000 + clip_len])] {
                            let dest_scan = &mut dest[..dest_len];
                            match src_format {
                                DibFormat::Bgr | DibFormat::Bgrx | DibFormat::Bgra => {
                                    compositor.composite_rgb_bitmap_line(dest_scan, src, 9, clip);
                                }
                                DibFormat::Rgb1bpp | DibFormat::Rgb8bpp => {
                                    compositor
                                        .composite_pal_bitmap_line(dest_scan, src, 5, 9, clip);
                                }
                                DibFormat::Mask8bpp => {
                                    compositor.composite_byte_mask_line(dest_scan, src, 9, clip);
                                }
                                _ => compositor.composite_bit_mask_line(dest_scan, src, 5, 9, clip),
                            }
                            // What is behind the scanline is not the row's.
                            assert_eq!(dest[dest_len..], whole[dest_len..]);
                            rows += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(rows, (2 * 7 + 3 * 7 * 2) * 3 * 6 * 2);
}

/// A width under zero composites nothing through a mask, as the loops of the
/// original run no round for it.
#[test]
fn negative_width_of_a_mask_is_an_empty_row() {
    for src_format in [DibFormat::Mask8bpp, DibFormat::Mask1bpp] {
        let mut compositor = ScanlineCompositor::new();
        assert!(compositor.init(
            DibFormat::Bgra,
            src_format,
            &[],
            0xffffffff,
            BlendMode::Normal,
            false
        ));
        let mut dest = [7u8; 16];
        if src_format == DibFormat::Mask8bpp {
            compositor.composite_byte_mask_line(&mut dest, &[255; 4], -1, None);
        } else {
            compositor.composite_bit_mask_line(&mut dest, &[255; 4], 0, -1, None);
        }
        assert_eq!(dest, [7u8; 16]);
    }
}

/// A palette that is given must have an entry for every colour of the
/// source. The original traps on a shorter one; the port refuses it.
#[test]
fn init_refuses_a_short_palette() {
    let palette = [0xff102030u32; 255];
    let mut compositor = ScanlineCompositor::new();
    for dest_format in [
        DibFormat::Rgb8bpp,
        DibFormat::Bgr,
        DibFormat::Bgrx,
        DibFormat::Bgra,
    ] {
        assert!(!compositor.init(
            dest_format,
            DibFormat::Rgb8bpp,
            &palette,
            0,
            BlendMode::Normal,
            false
        ));
        assert!(!compositor.init(
            dest_format,
            DibFormat::Rgb1bpp,
            &palette[..1],
            0,
            BlendMode::Normal,
            false
        ));
        // Longer than needed is fine, as in the original, which takes the
        // first entries.
        assert!(compositor.init(
            dest_format,
            DibFormat::Rgb1bpp,
            &palette,
            0,
            BlendMode::Normal,
            false
        ));
    }
    // Where the palette is not looked at, its length does not matter.
    assert!(compositor.init(
        DibFormat::Mask8bpp,
        DibFormat::Rgb8bpp,
        &palette,
        0,
        BlendMode::Normal,
        false
    ));
    assert!(compositor.init(
        DibFormat::Bgra,
        DibFormat::Bgra,
        &palette,
        0,
        BlendMode::Normal,
        false
    ));
}
