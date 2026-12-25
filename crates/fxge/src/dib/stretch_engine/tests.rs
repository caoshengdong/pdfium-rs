// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/dib/cstretchengine_unittest.cpp

use std::collections::BTreeMap;

use fxcrt::Rect;

use super::*;
use crate::dib::dibbase::{DibSpan, PaletteSpan, Scanline};
use crate::dib::dibitmap::DIBitmap;

// Discovered experimentally
const TOO_BIG_SRC_LEN: i32 = 20;
const TOO_BIG_DEST_LEN: i32 = 32 * 1024 * 1024 + 1;

/// Captures the scanlines `stretch_vert` composes, so a test can tell a row
/// that was zeroed apart from a copy of the row above it.
#[derive(Default)]
struct ScanlineRecorder {
    rows: BTreeMap<i32, Vec<u8>>,
}

impl ScanlineComposer for ScanlineRecorder {
    fn compose_scanline(&mut self, line: i32, scanline: &[u8]) {
        self.rows.insert(line, scanline.to_vec());
    }

    fn set_info(
        &mut self,
        _width: i32,
        _height: i32,
        _src_format: DibFormat,
        _src_palette: Vec<u32>,
    ) -> bool {
        true
    }
}

impl ScanlineRecorder {
    fn has_row(&self, line: i32) -> bool {
        self.rows.contains_key(&line)
    }

    fn row_is_all_zero(&self, line: i32) -> bool {
        self.rows[&line].iter().all(|byte| *byte == 0)
    }
}

/// What `CPDF_DIB` is to the engine in `OverflowInCtor` after `Load` has
/// failed for the dimensions: a bitmap with a size and without pixels.
struct UnloadedDib {
    width: i32,
    height: i32,
}

impl DIBBase for UnloadedDib {
    fn width(&self) -> i32 {
        self.width
    }
    fn height(&self) -> i32 {
        self.height
    }
    fn pitch(&self) -> u32 {
        0
    }
    fn format(&self) -> DibFormat {
        DibFormat::Invalid
    }
    fn palette(&self) -> PaletteSpan<'_> {
        DibSpan::Plain(&[])
    }
    fn get_scanline(&self, _line: i32) -> Scanline<'_> {
        DibSpan::Plain(&[])
    }
}

/// Says to pause every time it is asked, and counts how often that was.
#[derive(Default)]
struct AlwaysPause {
    asked: u32,
}

impl PauseIndicator for AlwaysPause {
    fn need_to_pause_now(&mut self) -> bool {
        self.asked += 1;
        true
    }
}

fn pixel_weight_sum(weights: Option<PixelWeight<'_>>) -> u32 {
    let weights = weights.expect("pixel weight");
    weights
        .get_weights()
        .iter()
        .fold(0u32, |sum, weight| sum.wrapping_add(*weight))
}

fn execute_one_stretch_test(dest_width: i32, src_width: i32, options: &ResampleOptions) {
    const EXPECTED_SUM: u32 = FIXED_POINT_ONE;
    let mut table = WeightTable::new();
    assert!(table.calculate_weights(dest_width, 0, dest_width, src_width, 0, src_width, options));
    for i in 0..dest_width {
        assert_eq!(
            EXPECTED_SUM,
            pixel_weight_sum(table.get_pixel_weight(i)),
            "for {{ {src_width}, {dest_width} }} at {i}"
        );
    }
}

fn execute_one_reversed_stretch_test(dest_width: i32, src_width: i32, options: &ResampleOptions) {
    const EXPECTED_SUM: u32 = FIXED_POINT_ONE;
    let mut table = WeightTable::new();
    assert!(table.calculate_weights(-dest_width, 0, dest_width, src_width, 0, src_width, options));
    for i in 0..dest_width {
        assert_eq!(
            EXPECTED_SUM,
            pixel_weight_sum(table.get_pixel_weight(i)),
            "for {{ {src_width}, {dest_width} }} at {i} (reversed)"
        );
    }
}

fn execute_stretch_tests(options: &ResampleOptions) {
    // Can't test everything, few random values chosen.
    const DEST_WIDTHS: [i32; 6] = [1, 2, 337, 512, 808, 2550];
    const SRC_WIDTHS: [i32; 6] = [1, 2, 187, 256, 809, 1110];
    for src_width in SRC_WIDTHS {
        for dest_width in DEST_WIDTHS {
            execute_one_stretch_test(dest_width, src_width, options);
            execute_one_reversed_stretch_test(dest_width, src_width, options);
        }
    }
}

#[test]
fn overflow_in_ctor() {
    let clip_rect = Rect::default();
    // Fail to load due to dimensions.
    let dib_source = UnloadedDib {
        width: 71000,
        height: 12500,
    };
    let engine = StretchEngine::new(
        DibFormat::Rgb8bpp,
        500,
        500,
        &clip_rect,
        &dib_source,
        &ResampleOptions::new(),
    );
    assert!(engine.get_resample_options_for_test().interpolate_bilinear);
    assert!(!engine.get_resample_options_for_test().halftone);
    assert!(!engine.get_resample_options_for_test().no_smoothing);
    assert!(!engine.get_resample_options_for_test().lossy);
}

#[test]
fn weight_rounding() {
    let options = ResampleOptions::new();
    execute_stretch_tests(&options);
}

#[test]
fn weight_rounding_no_smoothing() {
    let options = ResampleOptions {
        no_smoothing: true,
        ..ResampleOptions::new()
    };
    execute_stretch_tests(&options);
}

#[test]
fn weight_rounding_bilinear() {
    let options = ResampleOptions {
        interpolate_bilinear: true,
        ..ResampleOptions::new()
    };
    execute_stretch_tests(&options);
}

#[test]
fn weight_rounding_no_smoothing_bilinear() {
    let options = ResampleOptions {
        no_smoothing: true,
        interpolate_bilinear: true,
        ..ResampleOptions::new()
    };
    execute_stretch_tests(&options);
}

#[test]
fn zero_length_src() {
    let options = ResampleOptions::new();
    let mut table = WeightTable::new();
    assert!(table.calculate_weights(100, 0, 100, 0, 0, 0, &options));
}

#[test]
fn zero_length_src_no_smoothing() {
    let options = ResampleOptions {
        no_smoothing: true,
        ..ResampleOptions::new()
    };
    let mut table = WeightTable::new();
    assert!(table.calculate_weights(100, 0, 100, 0, 0, 0, &options));
}

#[test]
fn zero_length_src_bilinear() {
    let options = ResampleOptions {
        interpolate_bilinear: true,
        ..ResampleOptions::new()
    };
    let mut table = WeightTable::new();
    assert!(table.calculate_weights(100, 0, 100, 0, 0, 0, &options));
}

#[test]
fn zero_length_src_no_smoothing_bilinear() {
    let options = ResampleOptions {
        no_smoothing: true,
        interpolate_bilinear: true,
        ..ResampleOptions::new()
    };
    let mut table = WeightTable::new();
    assert!(table.calculate_weights(100, 0, 100, 0, 0, 0, &options));
}

// A source clip box that is empty in x leaves `src_max` at 0, so the
// area-average branch clamps a destination pixel's tap position from above
// against `src_max - 1`, i.e. -1. Regression test for storing that negative
// position; the degenerate entry must contribute no weight.
#[test]
fn empty_source_range_downscale() {
    let options = ResampleOptions::new();
    let mut table = WeightTable::new();
    assert!(table.calculate_weights(1, 0, 1, 100, 0, 0, &options));
    assert_eq!(0, pixel_weight_sum(table.get_pixel_weight(0)));
}

// Same degenerate source range, reached through the constructor rather than
// by calling `calculate_weights` directly: a horizontally mirrored
// destination whose clip box maps the source's right edge onto x == 0 leaves
// a source clip of zero width but non-zero height.
#[test]
fn mirrored_destination_empty_source_clip() {
    let mut source = DIBitmap::new();
    assert!(source.create(100, 50, DibFormat::Bgra));
    let mut engine = StretchEngine::new(
        DibFormat::Bgra,
        -100,
        50,
        &Rect::new(100, 0, 200, 50),
        &source,
        &ResampleOptions::new(),
    );
    assert!(engine.start_stretch_horz());
}

// The mirror image of the case above: here the source clip degenerates at the
// right edge, so `src_min` and `src_max` are both the source width. Clamping
// the tap position up to `src_min` would put it one past the last source
// pixel, which the horizontal pass then reads.
//
// This drives the horizontal pass directly instead of via `continue_`. The
// tap position is consumed by the horizontal pass, so stopping there still
// covers the case.
#[test]
fn empty_source_clip_at_right_edge() {
    let mut source = DIBitmap::new();
    assert!(source.create(100, 50, DibFormat::Bgra));
    let mut engine = StretchEngine::new(
        DibFormat::Bgra,
        100,
        50,
        &Rect::new(100, 0, 200, 50),
        &source,
        &ResampleOptions::new(),
    );
    assert!(engine.start_stretch_horz());
    assert!(!engine.continue_stretch_horz(None));
}

// The vertical pass can be handed an empty tap range even when the source clip
// is not degenerate, which is the case the three tests above cannot reach --
// `start_stretch_horz` rejects a zero-height source clip, so `src_min ==
// src_max` never survives to `stretch_vert`.
//
// The geometry that does reach it: a vertically mirrored destination
// (`dest_height < 0`) whose clip box straddles the bottom edge of the
// destination. The constructor maps the clip box back to source space and then
// clamps it, raising `src_clip.top` from -25 to 0; the per-row tap position
// that `calculate_weights` computes afterwards is not clamped the same way,
// so the lower destination rows land above the clamped clip and get
// `src_start = src_min`, `src_end = pixel_pos < src_min` -- an empty range.
//
// This matters because the row-wide accumulator of `stretch_vert` is
// allocated once outside the row loop and reused. A row with no taps writes
// nothing into it, so failing to zero it for that row would repeat the last
// row that did have taps. The source here is opaque white, which makes a
// repeated row and a zeroed row tell apart.
#[test]
fn empty_source_range_in_vertical_pass() {
    let mut source = DIBitmap::new();
    assert!(source.create(100, 50, DibFormat::Bgr));
    source.clear(0xffffffff);

    let options = ResampleOptions {
        no_smoothing: true,
        ..ResampleOptions::new()
    };

    let mut recorder = ScanlineRecorder::default();
    let mut engine = StretchEngine::new(
        DibFormat::Bgr,
        100,
        -50,
        &Rect::new(0, 25, 100, 75),
        &source,
        &options,
    );
    assert!(engine.start_stretch_horz());
    assert!(!engine.continue_stretch_horz(None));
    engine.stretch_vert(&mut recorder);

    // Destination rows 25..49 tap source rows 24..0 and must be opaque; the
    // clip box runs to 75, and rows 50..74 tap nothing.
    for line in 0..25 {
        assert!(recorder.has_row(line), "line {line}");
        assert!(!recorder.row_is_all_zero(line), "line {line}");
    }
    for line in 25..50 {
        assert!(recorder.has_row(line), "line {line}");
        assert!(recorder.row_is_all_zero(line), "line {line}");
    }
}

#[test]
fn zero_length_dest() {
    let options = ResampleOptions::new();
    let mut table = WeightTable::new();
    assert!(table.calculate_weights(0, 0, 0, 100, 0, 100, &options));
}

#[test]
fn too_many_weights() {
    let options = ResampleOptions::new();
    let mut table = WeightTable::new();
    assert!(!table.calculate_weights(
        TOO_BIG_DEST_LEN,
        0,
        TOO_BIG_DEST_LEN,
        TOO_BIG_SRC_LEN,
        0,
        TOO_BIG_SRC_LEN,
        &options
    ));
}

// `HorzRunSimdMatchesScalarReference`, `HorzRunAlphaSimdMatchesScalarReference`
// and `HorzRunSimdProcessesEveryGroup` test the Highway kernels for groups of
// four columns against the arithmetic of the per-column path. The original
// skips all three when `StretchHorzSimdAvailable()` is false, which it is for
// the port: there are no kernels, and every column takes the per-column path
// that tests/stretch_reference.rs compares with the original.
#[test]
fn horz_run_simd_matches_scalar_reference() {
    assert!(!stretch_horz_simd_available());
}

#[test]
fn horz_run_alpha_simd_matches_scalar_reference() {
    assert!(!stretch_horz_simd_available());
}

#[test]
fn horz_run_simd_processes_every_group() {
    assert!(!stretch_horz_simd_available());
}

// What follows is not in the original.

/// A source of more than a row of pause checks stops when it is told to and
/// comes to the same result as one that is never paused.
#[test]
fn pause_and_continue() {
    let mut source = DIBitmap::new();
    assert!(source.create(7, 45, DibFormat::Mask8bpp));
    for row in 0..45 {
        for (col, pixel) in source.writable_scanline(row).iter_mut().take(7).enumerate() {
            *pixel = (row * 5 + col as i32 * 31) as u8;
        }
    }
    let clip = Rect::new(0, 0, 13, 20);
    let options = ResampleOptions::new();

    let mut unpaused = ScanlineRecorder::default();
    let mut engine = StretchEngine::new(DibFormat::Mask8bpp, 13, 20, &clip, &source, &options);
    assert!(engine.start_stretch_horz());
    assert!(!engine.continue_(&mut unpaused, None));

    let mut paused = ScanlineRecorder::default();
    let mut pause = AlwaysPause::default();
    let mut engine = StretchEngine::new(DibFormat::Mask8bpp, 13, 20, &clip, &source, &options);
    assert!(engine.start_stretch_horz());
    let mut rounds = 0;
    while engine.continue_(&mut paused, Some(&mut pause)) {
        rounds += 1;
        assert!(paused.rows.is_empty());
    }
    // 45 source rows, a question after every tenth.
    assert_eq!(4, rounds);
    assert_eq!(4, pause.asked);
    assert_eq!(20, paused.rows.len());
    assert_eq!(unpaused.rows, paused.rows);
    // An engine that is done stays done.
    assert!(!engine.continue_(&mut paused, None));
}

/// An engine that cannot be made (here: a width without a pitch) does
/// nothing.
#[test]
fn inert_engine() {
    let mut source = DIBitmap::new();
    assert!(source.create(4, 4, DibFormat::Bgr));
    let mut recorder = ScanlineRecorder::default();
    for clip in [
        Rect::new(0, 0, i32::MAX, 4),
        Rect::new(5, 0, 2, 4),
        Rect::default(),
    ] {
        let mut engine = StretchEngine::new(
            DibFormat::Bgr,
            8,
            8,
            &clip,
            &source,
            &ResampleOptions::new(),
        );
        assert!(!engine.start_stretch_horz());
        assert!(!engine.continue_(&mut recorder, None));
    }
    let mut engine = StretchEngine::new(
        DibFormat::Bgr,
        2 * 1024 * 1024,
        8,
        &Rect::new(0, 0, 8, 8),
        &source,
        &ResampleOptions::new(),
    );
    assert!(!engine.start_stretch_horz());
    assert!(!engine.continue_(&mut recorder, None));
    assert!(recorder.rows.is_empty());
}
