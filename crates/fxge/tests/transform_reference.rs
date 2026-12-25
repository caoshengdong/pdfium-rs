// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The image transformer against the original.
//!
//! `tests/data/transform/cases.txt` holds the cases, one a line, that
//! `tests/data/transform/ref/gen_cases.py` writes (and describes).
//! `tests/data/transform/expected.bin` holds, for every case, what PDFium's
//! own `CFX_ImageTransformer` made of it: the output of
//! `tests/data/transform/ref/driver.cpp`, built from the original C++ by
//! `tests/data/transform/ref/build.sh`. To make the data again:
//!
//! ```sh
//! cd crates/fxge/tests/data/transform
//! python3 ref/gen_cases.py > cases.txt
//! sh ref/build.sh <pdfium-src> <out-dir>
//! <out-dir>/driver cases.txt expected.bin
//! ```
//!
//! Here every case is run through the port, and what `Continue` returned,
//! the result rectangle, and the format, the size, the pitch, the palette
//! and every byte of the bitmap, the unused ones at the end of each row
//! included, have to be those of the original. Every case is run twice: with
//! the bitmap itself as the source and with a shared source (`DibSource`),
//! whose scanlines are borrowed from a `RefCell`.

use std::cell::RefCell;
use std::rc::Rc;

use fxcrt::{Matrix, Rect};
use fxge::dib::{DIBitmap, DibFormat, DibSource, ImageTransformer, ResampleOptions};
use fxge::pause::PauseIndicator;

const CASES: &str = include_str!("data/transform/cases.txt");
const EXPECTED: &[u8] = include_bytes!("data/transform/expected.bin");

/// xorshift32, and the bytes that the driver makes from it.
struct Rng {
    state: u32,
}

impl Rng {
    fn next(&mut self) -> u32 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 17;
        self.state ^= self.state << 5;
        self.state
    }

    fn byte(&mut self) -> u8 {
        const EDGE: [u8; 6] = [0, 1, 127, 128, 254, 255];
        let r = self.next();
        if r & 3 == 0 {
            return EDGE[((r >> 8) % 6) as usize];
        }
        (r >> 16) as u8
    }
}

fn source_kind(name: &str) -> (DibFormat, bool) {
    match name {
        "mask1" => (DibFormat::Mask1bpp, false),
        "rgb1" => (DibFormat::Rgb1bpp, false),
        "rgb1p" => (DibFormat::Rgb1bpp, true),
        "mask8" => (DibFormat::Mask8bpp, false),
        "rgb8" => (DibFormat::Rgb8bpp, false),
        "rgb8p" => (DibFormat::Rgb8bpp, true),
        "bgr" => (DibFormat::Bgr, false),
        "bgrx" => (DibFormat::Bgrx, false),
        "bgra" => (DibFormat::Bgra, false),
        _ => panic!("unknown format {name}"),
    }
}

fn make_source(
    format: DibFormat,
    has_palette: bool,
    width: i32,
    height: i32,
    seed: u32,
) -> DIBitmap {
    let mut bitmap = DIBitmap::new();
    assert!(bitmap.create(width, height, format));
    let mut rng = Rng { state: seed };
    if has_palette {
        let count = if format.bpp() == 1 { 2 } else { 256 };
        let palette: Vec<u32> = (0..count)
            .map(|_| 0xff000000 | (rng.next() & 0xffffff))
            .collect();
        bitmap.set_palette(&palette);
    }
    for byte in bitmap.writable_buffer() {
        *byte = rng.byte();
    }
    if format == DibFormat::Bgra {
        for row in 0..height {
            let scanline = bitmap.writable_scanline(row);
            for col in 0..width as usize {
                if rng.next() & 3 == 0 {
                    scanline[col * 4 + 3] = 0;
                }
            }
        }
    }
    bitmap
}

/// What the driver writes for a case.
#[derive(Debug, PartialEq)]
struct Outcome {
    paused: bool,
    result: [i32; 4],
    bitmap: Option<Bitmap>,
}

#[derive(PartialEq)]
struct Bitmap {
    format: u16,
    width: i32,
    height: i32,
    pitch: u32,
    palette: Vec<u32>,
    pixels: Vec<u8>,
}

impl std::fmt::Debug for Bitmap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(
            f,
            "format {:#x}, {} x {}, pitch {}, palette {:x?}",
            self.format, self.width, self.height, self.pitch, self.palette
        )?;
        for row in self.pixels.chunks(self.pitch.max(1) as usize) {
            writeln!(f, "  {row:02x?}")?;
        }
        Ok(())
    }
}

impl Bitmap {
    fn of(bitmap: &DIBitmap) -> Self {
        Self {
            format: bitmap.format() as u16,
            width: bitmap.width(),
            height: bitmap.height(),
            pitch: bitmap.pitch(),
            palette: bitmap.palette_slice().to_vec(),
            pixels: bitmap.buffer().to_vec(),
        }
    }
}

struct Reader<'a> {
    data: &'a [u8],
}

impl Reader<'_> {
    fn take(&mut self, count: usize) -> &[u8] {
        let (head, tail) = self.data.split_at(count);
        self.data = tail;
        head
    }

    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }

    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take(2).try_into().unwrap())
    }

    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }

    /// The record of a case: `None` if the original trapped.
    fn outcome(&mut self) -> Option<Outcome> {
        let paused = self.u8();
        if paused == 0xff {
            return None;
        }
        let paused = paused != 0;
        let result = [
            self.u32() as i32,
            self.u32() as i32,
            self.u32() as i32,
            self.u32() as i32,
        ];
        if self.u8() == 0 {
            return Some(Outcome {
                paused,
                result,
                bitmap: None,
            });
        }
        let format = self.u16();
        let width = self.u32() as i32;
        let height = self.u32() as i32;
        let pitch = self.u32();
        let palette_len = self.u32() as usize;
        let palette = (0..palette_len).map(|_| self.u32()).collect();
        let pixels = self.take(height as usize * pitch as usize).to_vec();
        Some(Outcome {
            paused,
            result,
            bitmap: Some(Bitmap {
                format,
                width,
                height,
                pitch,
                palette,
                pixels,
            }),
        })
    }
}

/// A case of `cases.txt`.
struct Case {
    source: DIBitmap,
    matrix: Matrix,
    clip: Option<Rect>,
    options: ResampleOptions,
}

fn parse_case(line: &str) -> Case {
    let mut fields = line.split_ascii_whitespace();
    let mut next = || {
        fields
            .next()
            .unwrap_or_else(|| panic!("short case: {line}"))
    };
    let int = |text: &str| {
        text.parse::<i64>()
            .unwrap_or_else(|_| panic!("bad number in: {line}"))
    };
    let (src_format, has_palette) = source_kind(next());
    let src_w = int(next()) as i32;
    let src_h = int(next()) as i32;
    let mut float = || {
        f32::from_bits(
            u32::from_str_radix(next(), 16).unwrap_or_else(|_| panic!("bad float in: {line}")),
        )
    };
    let matrix = Matrix::new(float(), float(), float(), float(), float(), float());
    let clip = match next() {
        "-" => None,
        text => {
            let v: Vec<i32> = text.split(',').map(|part| int(part) as i32).collect();
            assert_eq!(4, v.len(), "bad clip in: {line}");
            Some(Rect::new(v[0], v[1], v[2], v[3]))
        }
    };
    let opts = int(next());
    let seed = int(next()) as u32;
    let options = ResampleOptions {
        interpolate_bilinear: opts & 1 != 0,
        halftone: opts & 2 != 0,
        no_smoothing: opts & 4 != 0,
        lossy: opts & 8 != 0,
    };
    Case {
        source: make_source(src_format, has_palette, src_w, src_h, seed),
        matrix,
        clip,
        options,
    }
}

fn outcome_of<S: fxge::dib::DIBBase>(
    mut transformer: ImageTransformer<S>,
    pause: Option<&mut dyn PauseIndicator>,
) -> Outcome {
    let paused = transformer.continue_(pause);
    let result = *transformer.result();
    Outcome {
        paused,
        result: [result.left, result.top, result.right, result.bottom],
        bitmap: transformer.detach_bitmap().as_ref().map(Bitmap::of),
    }
}

/// The case with the bitmap itself as the source, and with a shared one.
fn run_case(case: Case) -> (Outcome, Outcome) {
    let direct = outcome_of(
        ImageTransformer::new(&case.source, &case.matrix, case.options, case.clip.as_ref()),
        None,
    );
    let shared: DibSource = Rc::new(RefCell::new(case.source));
    let through_cell = outcome_of(
        ImageTransformer::new(
            Rc::clone(&shared),
            &case.matrix,
            case.options,
            case.clip.as_ref(),
        ),
        None,
    );
    (direct, through_cell)
}

#[test]
fn transform_matches_pdfium() {
    let mut expected = Reader { data: EXPECTED };
    let mut compared = 0;
    let mut trapped = 0;
    let mut with_bitmap = 0;
    let mut failures = Vec::new();
    for line in CASES.lines().filter(|line| !line.is_empty()) {
        let (direct, through_cell) = run_case(parse_case(line));
        assert_eq!(direct, through_cell, "case: {line}");
        match expected.outcome() {
            Some(expected) => {
                compared += 1;
                with_bitmap += usize::from(expected.bitmap.is_some());
                if direct != expected {
                    if failures.len() < 5 {
                        failures.push(format!(
                            "case: {line}\nexpected: {expected:?}\nactual: {direct:?}"
                        ));
                    } else {
                        failures.push(String::new());
                    }
                }
            }
            None => trapped += 1,
        }
    }
    assert!(
        expected.data.is_empty(),
        "{} bytes of expected.bin left",
        expected.data.len()
    );
    assert!(
        failures.is_empty(),
        "{} of {compared} cases differ from PDFium:\n{}",
        failures.len(),
        failures.join("\n")
    );
    // The numbers the driver reported when the data was made.
    assert_eq!(1944, compared);
    assert_eq!(0, trapped);
    assert_eq!(1781, with_bitmap);
}

/// A source of a million pixels and more is stretched in `Continue`, which
/// a pause indicator stops; going on after every stop gives the bitmap that
/// going through at once gives.
#[test]
fn transform_can_be_paused() {
    struct Always(u32);
    impl PauseIndicator for Always {
        fn need_to_pause_now(&mut self) -> bool {
            self.0 += 1;
            true
        }
    }

    let mut large = 0;
    for line in CASES.lines().filter(|line| !line.is_empty()) {
        let case = parse_case(line);
        if i64::from(case.source.width()) * i64::from(case.source.height()) < 1_000_000 {
            continue;
        }
        large += 1;
        let at_once = outcome_of(
            ImageTransformer::new(&case.source, &case.matrix, case.options, case.clip.as_ref()),
            None,
        );
        assert!(at_once.bitmap.is_some(), "case: {line}");

        let mut transformer =
            ImageTransformer::new(&case.source, &case.matrix, case.options, case.clip.as_ref());
        let mut pause = Always(0);
        let mut stops = 0;
        while transformer.continue_(Some(&mut pause)) {
            stops += 1;
            assert!(stops < 10_000_000, "case: {line}");
        }
        assert!(stops > 0, "case: {line}");
        let result = *transformer.result();
        let in_steps = Outcome {
            paused: false,
            result: [result.left, result.top, result.right, result.bottom],
            bitmap: transformer.detach_bitmap().as_ref().map(Bitmap::of),
        };
        assert_eq!(at_once, in_steps, "case: {line}");
        // Nothing is left to do or to give.
        assert!(!transformer.continue_(None));
        assert!(transformer.detach_bitmap().is_none());
    }
    assert_eq!(4, large);
}

/// What the reference cannot say, because the original overflows an `int`
/// or converts a float that no `int` holds there: the port does not panic.
#[test]
fn transform_does_not_panic_on_wild_matrices() {
    const WILD: [f32; 17] = [
        0.0,
        -0.0,
        1.0e-30,
        0.4,
        -0.5,
        7.0,
        -13.5,
        1048576.0,
        -1048577.0,
        2147483648.0,
        -2147483648.0,
        3.0e9,
        -3.0e9,
        1.0e30,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    let clips = [
        None,
        Some(Rect::new(0, 0, 10, 10)),
        Some(Rect::new(-5, -5, 5, 5)),
        Some(Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX)),
        Some(Rect::new(i32::MAX - 4, i32::MAX - 4, i32::MAX, i32::MAX)),
        Some(Rect::new(i32::MIN, i32::MIN, i32::MIN + 6, i32::MIN + 6)),
    ];
    let sources = [
        make_source(DibFormat::Mask8bpp, false, 3, 2, 3),
        make_source(DibFormat::Rgb1bpp, true, 3, 2, 5),
        make_source(DibFormat::Bgra, false, 3, 2, 7),
    ];

    let mut rng = Rng { state: 0x2545f491 };
    let mut made = 0;
    let mut tried = 0;
    for round in 0..6000 {
        // Seven numbers in eight are of the first seven, the tame ones.
        let mut pick = || {
            let r = rng.next() >> 7;
            let count = if r & 7 == 0 { WILD.len() } else { 7 };
            WILD[(r >> 3) as usize % count]
        };
        let matrix = Matrix::new(pick(), pick(), pick(), pick(), pick(), pick());
        let clip = clips[round % clips.len()];
        let source = &sources[round % sources.len()];
        // What is made has to be small. Without a clip it is as large as
        // the rectangle the unit square is mapped to; with the whole device
        // as the clip, as large as the matrix makes it.
        let unit = matrix.get_unit_rect().get_closest_rect();
        let small_unit = unit
            .width()
            .checked_mul(unit.height())
            .is_some_and(|area| (0..=1 << 16).contains(&area));
        let small_clip = clip.is_some_and(|clip| (0..=16).contains(&clip.width()));
        if !small_clip && !small_unit {
            continue;
        }
        tried += 1;
        let mut transformer =
            ImageTransformer::new(source, &matrix, ResampleOptions::new(), clip.as_ref());
        assert!(!transformer.continue_(None));
        made += usize::from(transformer.detach_bitmap().is_some());
    }
    assert!(tried > 3000, "{tried}");
    assert!(made > 1000, "{made}");
}
