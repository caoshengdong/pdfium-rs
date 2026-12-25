// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The stretch engine against the original.
//!
//! `tests/data/stretch/cases.txt` holds the cases, one a line, that
//! `tests/data/stretch/ref/gen_cases.py` writes (and describes).
//! `tests/data/stretch/expected.bin` holds, for every case, the bitmap that
//! PDFium's own `CFX_ImageStretcher` and `CStretchEngine` made of it: the
//! output of `tests/data/stretch/ref/driver.cpp`, built from the original
//! C++ by `tests/data/stretch/ref/build.sh`. To make the data again:
//!
//! ```sh
//! cd crates/fxge/tests/data/stretch
//! python3 ref/gen_cases.py > cases.txt
//! sh ref/build.sh <pdfium-src> <out-dir>
//! <out-dir>/driver cases.txt expected.bin
//! ```
//!
//! Here every case is run through the port, and the format, the size, the
//! pitch, the palette and every byte of the result, the unused ones at the
//! end of each row included, have to be those of the original. In the cases
//! in which the original stops in a `CHECK` (it reads a tap that is outside
//! the source row) the port has nothing to be compared with; they are run to
//! see that the port does not panic.

use fxcrt::Rect;
use fxge::dib::{
    BitmapStorer, DIBitmap, DibFormat, ImageStretcher, ResampleOptions, ScanlineComposer,
    StretchEngine,
};

const CASES: &str = include_str!("data/stretch/cases.txt");
const EXPECTED: &[u8] = include_bytes!("data/stretch/expected.bin");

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
    started: bool,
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
        let started = self.u8();
        if started == 0xff {
            return None;
        }
        let started = started != 0;
        if self.u8() == 0 {
            return Some(Outcome {
                started,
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
            started,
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

fn run_case(line: &str) -> Outcome {
    let mut fields = line.split_ascii_whitespace();
    let mut next = || {
        fields
            .next()
            .unwrap_or_else(|| panic!("short case: {line}"))
    };
    let mode = next();
    let (src_format, has_palette) = source_kind(next());
    let mut int = || {
        next()
            .parse::<i64>()
            .unwrap_or_else(|_| panic!("bad number in: {line}"))
    };
    let src_w = int() as i32;
    let src_h = int() as i32;
    let dest_w = int() as i32;
    let dest_h = int() as i32;
    let clip = Rect::new(int() as i32, int() as i32, int() as i32, int() as i32);
    let opts = int();
    let seed = int() as u32;
    let options = ResampleOptions {
        interpolate_bilinear: opts & 1 != 0,
        halftone: opts & 2 != 0,
        no_smoothing: opts & 4 != 0,
        lossy: opts & 8 != 0,
    };
    let source = make_source(src_format, has_palette, src_w, src_h, seed);

    let mut storer = BitmapStorer::new();
    let started = match mode {
        "S" => {
            let mut stretcher = ImageStretcher::new(&source, dest_w, dest_h, clip, options);
            let started = stretcher.start(&mut storer);
            if started {
                stretcher.continue_(&mut storer, None);
            }
            started
        }
        "E" => {
            let (dest_format, _) = source_kind(next());
            assert!(storer.set_info(clip.width(), clip.height(), dest_format, Vec::new()));
            let mut engine =
                StretchEngine::new(dest_format, dest_w, dest_h, &clip, &source, &options);
            let started = engine.start_stretch_horz();
            engine.continue_(&mut storer, None);
            started
        }
        _ => panic!("unknown mode in: {line}"),
    };
    let bitmap = storer.detach().map(|bitmap| Bitmap {
        format: bitmap.format() as u16,
        width: bitmap.width(),
        height: bitmap.height(),
        pitch: bitmap.pitch(),
        palette: bitmap.palette_slice().to_vec(),
        pixels: bitmap.buffer().to_vec(),
    });
    Outcome { started, bitmap }
}

#[test]
fn stretch_matches_pdfium() {
    let mut expected = Reader { data: EXPECTED };
    let mut compared = 0;
    let mut trapped = 0;
    let mut with_bitmap = 0;
    let mut failures = Vec::new();
    for line in CASES.lines().filter(|line| !line.is_empty()) {
        let actual = run_case(line);
        match expected.outcome() {
            Some(expected) => {
                compared += 1;
                with_bitmap += usize::from(expected.bitmap.is_some());
                if actual != expected {
                    if failures.len() < 5 {
                        failures.push(format!(
                            "case: {line}\nexpected: {expected:?}\nactual: {actual:?}"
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
    assert_eq!(1126, compared);
    assert_eq!(62, trapped);
    assert!(with_bitmap > 1100, "{with_bitmap}");
}

/// What the reference cannot say, because the original stops in a `CHECK`
/// or reads outside its buffers there: the port goes on and does not panic.
#[test]
fn stretch_does_not_panic_where_pdfium_traps() {
    /// Takes whatever it is given.
    struct Sink(usize);
    impl ScanlineComposer for Sink {
        fn compose_scanline(&mut self, _line: i32, scanline: &[u8]) {
            self.0 += scanline.len();
        }
        fn set_info(&mut self, _: i32, _: i32, _: DibFormat, _: Vec<u32>) -> bool {
            true
        }
    }

    let formats = [
        DibFormat::Mask1bpp,
        DibFormat::Rgb1bpp,
        DibFormat::Mask8bpp,
        DibFormat::Rgb8bpp,
        DibFormat::Bgr,
        DibFormat::Bgrx,
        DibFormat::Bgra,
    ];
    let dest_formats = [
        DibFormat::Invalid,
        DibFormat::Mask1bpp,
        DibFormat::Rgb1bpp,
        DibFormat::Mask8bpp,
        DibFormat::Rgb8bpp,
        DibFormat::Bgr,
        DibFormat::Bgrx,
        DibFormat::Bgra,
    ];
    let clips = [
        Rect::new(0, 0, 9, 7),
        Rect::new(-40, -30, 50, 40),
        Rect::new(200, 100, 230, 120),
        Rect::new(-300, 0, -280, 9),
    ];
    let mut seed = 1;
    for src_format in formats {
        for has_palette in [false, true] {
            if has_palette && src_format.bpp() > 8 {
                continue;
            }
            for dest_format in dest_formats {
                // The engine expects kBgra for a source with alpha, and says
                // so in a debug assertion.
                if src_format == DibFormat::Bgra && dest_format != DibFormat::Bgra {
                    continue;
                }
                for (dest_w, dest_h) in [(9, 7), (-9, 7), (30, -20), (-2, -3)] {
                    for clip in clips {
                        for opts in [0, 1, 4, 5] {
                            seed += 2;
                            let has_palette = has_palette && !src_format.is_mask();
                            let source = make_source(src_format, has_palette, 11, 6, seed);
                            let options = ResampleOptions {
                                interpolate_bilinear: opts & 1 != 0,
                                no_smoothing: opts & 4 != 0,
                                ..ResampleOptions::new()
                            };
                            let mut sink = Sink(0);
                            let mut engine = StretchEngine::new(
                                dest_format,
                                dest_w,
                                dest_h,
                                &clip,
                                &source,
                                &options,
                            );
                            engine.start_stretch_horz();
                            assert!(!engine.continue_(&mut sink, None));
                        }
                    }
                }
            }
        }
    }
}
