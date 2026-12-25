// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Nothing in the crate may panic on input.
//!
//! Every public entry point is called a few thousand times with values that
//! a PDF can put there: sizes and offsets from `i32::MIN` to `i32::MAX`,
//! coordinates and matrices that are NaN, infinite, enormous or denormal,
//! dash arrays of any content, palettes of any length, sources whose
//! scanlines are shorter than they say, the bitmap of a device given to the
//! device as a source. The values come from a small xorshift generator with
//! fixed seeds, so that a failure repeats. What is returned is not looked
//! at: a panic is the only thing that fails these tests, and the tests of
//! the values are elsewhere.
//!
//! Bitmaps stay small. Sizes that are asked for are either small or so
//! large that the request has to be refused.
//!
//! `FXGE_STRESS_FACTOR=20 cargo test --test robustness` runs twenty times
//! as many rounds of everything, and `FXGE_STRESS_SEED=3` runs them with
//! other values.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use fxcrt::{FloatRect, Matrix, PointF, Rect};
use fxge::agg_driver::{AggBitmapComposer, AggClipRgn, AggDeviceDriver, AggImageRenderer};
use fxge::calculate_pitch::{calculate_pitch8, calculate_pitch32};
use fxge::color::{Color, ColorType};
use fxge::device::{
    BorderStyle, Continuation, DisplayListDeviceDriver, RenderDevice, RenderDeviceDriver,
    StateRestorer, draw_focus_rect,
};
use fxge::dib::blend::blend;
use fxge::dib::dibbase::convert_buffer;
use fxge::dib::stretch_engine::WeightTable;
use fxge::dib::{
    BitmapRef, BitmapStorer, BlendMode, DIBBase, DIBitmap, DibFormat, DibSource, ImageStretcher,
    ImageTransformer, PaletteSpan, ResampleOptions, Scanline, ScanlineComposer, ScanlineCompositor,
    StretchEngine, adobe_cmyk_to_standard_rgb, adobe_cmyk_to_standard_rgb_f,
};
use fxge::fill_render_options::{FillRenderOptions, FillType};
use fxge::graphstate::{GraphState, GraphStateData, LineCap, LineJoin};
use fxge::path::{Path, PathPoint, PathPointType};
use fxge::pause::PauseIndicator;

// ---------------------------------------------------------------------------
// The generator.

struct Rng(u64);

const HOSTILE_INTS: [i32; 24] = [
    i32::MIN,
    i32::MIN + 1,
    -0x4000_0000,
    -65537,
    -65536,
    -257,
    -256,
    -33,
    -9,
    -8,
    -2,
    -1,
    0,
    1,
    2,
    7,
    8,
    9,
    255,
    256,
    65536,
    0x4000_0000,
    i32::MAX - 1,
    i32::MAX,
];

const HOSTILE_FLOATS: [f32; 26] = [
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::MAX,
    f32::MIN,
    3.4e38,
    -3.4e38,
    f32::MIN_POSITIVE,
    -f32::MIN_POSITIVE,
    1.0e-45,
    -1.0e-45,
    0.0,
    -0.0,
    1.0,
    -1.0,
    0.5,
    -0.5,
    2147483648.0,
    -2147483904.0,
    4294967296.0,
    1.0e9,
    -1.0e9,
    65536.0,
    50000.5,
    -50000.5,
    f32::EPSILON,
];

const FORMATS: [DibFormat; 7] = [
    DibFormat::Rgb1bpp,
    DibFormat::Rgb8bpp,
    DibFormat::Bgr,
    DibFormat::Bgrx,
    DibFormat::Mask1bpp,
    DibFormat::Mask8bpp,
    DibFormat::Bgra,
];

/// `count` rounds, times the factor in the environment.
fn rounds(count: usize) -> usize {
    let factor = std::env::var("FXGE_STRESS_FACTOR")
        .ok()
        .and_then(|factor| factor.parse().ok())
        .unwrap_or(1);
    count.saturating_mul(factor)
}

impl Rng {
    fn new(seed: u64) -> Self {
        // Other values with `FXGE_STRESS_SEED` in the environment.
        let other = std::env::var("FXGE_STRESS_SEED")
            .ok()
            .and_then(|seed| seed.parse::<u64>().ok())
            .unwrap_or(0);
        let seed = seed.wrapping_add(other.wrapping_mul(1000));
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn u32(&mut self) -> u32 {
        (self.next() >> 32) as u32
    }

    /// From 0 to `n - 1`.
    fn below(&mut self, n: u32) -> u32 {
        if n == 0 { 0 } else { self.u32() % n }
    }

    /// From `lo` to `hi`.
    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + self.below((hi - lo + 1) as u32) as i32
    }

    /// One time in `n`.
    fn one_in(&mut self, n: u32) -> bool {
        self.below(n) == 0
    }

    fn flag(&mut self) -> bool {
        self.one_in(2)
    }

    fn pick<T: Copy>(&mut self, values: &[T]) -> T {
        values[self.below(values.len() as u32) as usize]
    }

    /// Any int: often small, often at an edge, sometimes anything.
    fn int(&mut self) -> i32 {
        match self.below(8) {
            0..=3 => self.range(-40, 40),
            4 | 5 => self.pick(&HOSTILE_INTS),
            6 => self.pick(&HOSTILE_INTS).wrapping_add(self.range(-3, 3)),
            _ => self.u32() as i32,
        }
    }

    /// A small int, now and then a hostile one.
    fn mostly_small(&mut self, lo: i32, hi: i32) -> i32 {
        if self.one_in(6) {
            self.int()
        } else {
            self.range(lo, hi)
        }
    }

    /// Any float: often tame, often special, sometimes any bit pattern.
    fn float(&mut self) -> f32 {
        match self.below(8) {
            0..=2 => self.range(-4000, 4000) as f32 / 64.0,
            3 => self.range(-100_000, 100_000) as f32 / 3.0,
            4 | 5 => self.pick(&HOSTILE_FLOATS),
            6 => self.pick(&HOSTILE_FLOATS) * self.range(-3, 3) as f32,
            _ => f32::from_bits(self.u32()),
        }
    }

    /// A float that mostly lands on a small device.
    fn mostly_tame(&mut self) -> f32 {
        if self.one_in(8) {
            self.float()
        } else {
            self.range(-2000, 6000) as f32 / 64.0
        }
    }

    fn color(&mut self) -> u32 {
        match self.below(6) {
            0 => 0,
            1 => 0xffff_ffff,
            2 => 0xff00_0000 | self.u32(),
            3 => self.u32() & 0x00ff_ffff,
            _ => self.u32(),
        }
    }

    fn format(&mut self) -> DibFormat {
        self.pick(&FORMATS)
    }

    fn any_format(&mut self) -> DibFormat {
        if self.one_in(10) {
            DibFormat::Invalid
        } else {
            self.format()
        }
    }

    fn blend_mode(&mut self) -> BlendMode {
        if self.flag() {
            BlendMode::Normal
        } else {
            self.pick(&BlendMode::ALL)
        }
    }

    fn options(&mut self) -> ResampleOptions {
        ResampleOptions {
            interpolate_bilinear: self.flag(),
            halftone: self.one_in(4),
            no_smoothing: self.one_in(4),
            lossy: self.one_in(4),
        }
    }

    fn rect(&mut self) -> Rect {
        if self.one_in(3) {
            Rect::new(self.int(), self.int(), self.int(), self.int())
        } else {
            let left = self.range(-10, 40);
            let top = self.range(-10, 40);
            Rect::new(
                left,
                top,
                left + self.range(-3, 40),
                top + self.range(-3, 40),
            )
        }
    }

    /// Any rectangle but one that is wide: the engine that stretches has a
    /// scanline as wide as its rectangle, wherever that is, before it is
    /// asked for anything.
    fn unmade_rect(&mut self) -> Rect {
        let mut rect = self.rect();
        if rect.width() > 64 {
            std::mem::swap(&mut rect.left, &mut rect.right);
        }
        rect
    }

    /// A rectangle that is small wherever it is.
    fn small_rect(&mut self) -> Rect {
        let left = if self.one_in(6) {
            self.int().clamp(i32::MIN + 100, i32::MAX - 100)
        } else {
            self.range(-10, 40)
        };
        let top = if self.one_in(6) {
            self.int().clamp(i32::MIN + 100, i32::MAX - 100)
        } else {
            self.range(-10, 40)
        };
        Rect::new(
            left,
            top,
            left + self.range(-3, 40),
            top + self.range(-3, 40),
        )
    }

    fn point(&mut self) -> PointF {
        if self.one_in(5) {
            PointF::new(self.float(), self.float())
        } else {
            PointF::new(self.mostly_tame(), self.mostly_tame())
        }
    }

    fn float_rect(&mut self) -> FloatRect {
        FloatRect::new(
            self.mostly_tame(),
            self.mostly_tame(),
            self.mostly_tame(),
            self.mostly_tame(),
        )
    }

    /// Any matrix.
    fn matrix(&mut self) -> Matrix {
        match self.below(8) {
            0 => Matrix::default(),
            1 => Matrix::new(
                self.range(-300, 300) as f32 / 100.0,
                0.0,
                0.0,
                self.range(-300, 300) as f32 / 100.0,
                self.range(-20, 40) as f32,
                self.range(-20, 40) as f32,
            ),
            2 => Matrix::new(
                0.0,
                self.range(-300, 300) as f32 / 100.0,
                self.range(-300, 300) as f32 / 100.0,
                0.0,
                self.range(-20, 40) as f32,
                self.range(-20, 40) as f32,
            ),
            3 | 4 => Matrix::new(
                self.range(-300, 300) as f32 / 100.0,
                self.range(-300, 300) as f32 / 100.0,
                self.range(-300, 300) as f32 / 100.0,
                self.range(-300, 300) as f32 / 100.0,
                self.range(-20, 40) as f32,
                self.range(-20, 40) as f32,
            ),
            5 => Matrix::new(
                self.mostly_tame(),
                self.mostly_tame(),
                self.mostly_tame(),
                self.mostly_tame(),
                self.mostly_tame(),
                self.mostly_tame(),
            ),
            _ => Matrix::new(
                self.float(),
                self.float(),
                self.float(),
                self.float(),
                self.float(),
                self.float(),
            ),
        }
    }

    /// A matrix that takes the unit square to something of at most some
    /// tens of pixels, wherever that is.
    fn small_matrix(&mut self) -> Matrix {
        let mut m = Matrix::new(
            self.range(-3000, 3000) as f32 / 100.0,
            self.range(-3000, 3000) as f32 / 100.0,
            self.range(-3000, 3000) as f32 / 100.0,
            self.range(-3000, 3000) as f32 / 100.0,
            self.mostly_tame(),
            self.mostly_tame(),
        );
        match self.below(6) {
            0 => {
                m.b = 0.0;
                m.c = 0.0;
            }
            1 => {
                m.a = 0.0;
                m.d = 0.0;
            }
            2 => m.a = 0.0,
            3 => m.d = 0.0,
            _ => {}
        }
        m
    }

    /// A matrix that keeps what is small small: nothing is made more than
    /// three times as long.
    fn calm_matrix(&mut self) -> Matrix {
        let entry = |rng: &mut Self| rng.range(-200, 200) as f32 / 100.0;
        let (a, b, c, d) = (entry(self), entry(self), entry(self), entry(self));
        let (e, f) = (self.range(-20, 40) as f32, self.range(-20, 40) as f32);
        match self.below(4) {
            0 => Matrix::new(a, 0.0, 0.0, d, e, f),
            1 => Matrix::new(0.0, b, c, 0.0, e, f),
            _ => Matrix::new(a, b, c, d, e, f),
        }
    }

    /// A matrix to which a unit is millions of pixels, or a millionth of
    /// one, or not a number of them.
    fn extreme_matrix(&mut self) -> Matrix {
        match self.below(4) {
            0 => self.giant_matrix(),
            1 => {
                let entry = |rng: &mut Self| rng.range(-200, 200) as f32 / 1.0e9;
                let (a, b, c, d) = (entry(self), entry(self), entry(self), entry(self));
                Matrix::new(a, b, c, d, self.mostly_tame(), self.mostly_tame())
            }
            2 => {
                let odd = self.pick(&[f32::NAN, f32::INFINITY, f32::NEG_INFINITY]);
                Matrix::new(odd, odd, odd, odd, self.float(), self.float())
            }
            _ => Matrix::new(
                f32::NAN,
                self.float(),
                self.float(),
                f32::NAN,
                self.float(),
                self.float(),
            ),
        }
    }

    /// A matrix for an image: one that makes it small, or far too large to
    /// be made, or nothing that has a size. An image of a million pixels
    /// each way that is nearly flat is stretched to hundreds of megabytes
    /// before it is drawn, as it is in the original; that is not what is
    /// tried here.
    fn image_matrix(&mut self) -> Matrix {
        match self.below(8) {
            0 => self.giant_matrix(),
            1 => self.extreme_matrix(),
            2 => Matrix::default(),
            3 | 4 => self.small_matrix(),
            _ => self.placed_matrix(),
        }
    }

    /// A matrix that takes the unit square to where a small device is:
    /// upright, mirrored, turned by a quarter, or sheared.
    fn placed_matrix(&mut self) -> Matrix {
        let scale = |rng: &mut Rng| {
            let scale = rng.range(1, 30) as f32 + rng.range(0, 3) as f32 / 4.0;
            if rng.one_in(3) { -scale } else { scale }
        };
        let (x, y) = (scale(self), scale(self));
        let (e, f) = (self.range(-5, 25) as f32, self.range(-5, 25) as f32);
        // A mirrored image begins at its other side.
        let e = if x < 0.0 { e - x } else { e };
        let f = if y < 0.0 { f - y } else { f };
        match self.below(4) {
            0 | 1 => Matrix::new(x, 0.0, 0.0, y, e, f),
            2 => Matrix::new(0.0, y, x, 0.0, e, f),
            _ => Matrix::new(
                x,
                self.range(-8, 8) as f32,
                self.range(-8, 8) as f32,
                y,
                e,
                f,
            ),
        }
    }

    /// A matrix that takes the unit square to something far too large to
    /// be made.
    fn giant_matrix(&mut self) -> Matrix {
        let giant: [f32; 8] = [
            f32::INFINITY,
            f32::NEG_INFINITY,
            3.4e38,
            -3.4e38,
            1.0e12,
            -4.0e9,
            3.0e7,
            -2.0e6,
        ];
        // Giant both ways: something a million pixels wide and one pixel
        // high is made, here as in the original.
        let (a, d) = (self.pick(&giant), self.pick(&giant));
        let (b, c) = (self.range(-40, 40) as f32, self.range(-40, 40) as f32);
        let (e, f) = (self.range(-40, 40) as f32, self.range(-40, 40) as f32);
        if self.flag() {
            Matrix::new(a, b, c, d, e, f)
        } else {
            Matrix::new(b, a, d, c, e, f)
        }
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        let mode = self.below(4);
        (0..len)
            .map(|_| match mode {
                0 => 0,
                1 => 0xff,
                _ => self.u32() as u8,
            })
            .collect()
    }

    fn palette(&mut self, len: usize) -> Vec<u32> {
        (0..len).map(|_| self.color()).collect()
    }

    /// Fewer than `n` bytes.
    fn bytes_below(&mut self, n: u32) -> Vec<u8> {
        let len = self.below(n) as usize;
        self.bytes(len)
    }

    /// Fewer than `n` colours.
    fn palette_below(&mut self, n: u32) -> Vec<u32> {
        let len = self.below(n) as usize;
        self.palette(len)
    }

    /// A size that is small, or nothing, or far too large.
    fn size(&mut self) -> (i32, i32) {
        const GIANT: [i32; 6] = [
            i32::MAX,
            i32::MAX - 1,
            0x4000_0000,
            0x1000_0000,
            0x0200_0000,
            0x0010_0000,
        ];
        match self.below(10) {
            0 => (self.pick(&GIANT), self.pick(&GIANT)),
            1 => {
                let nothing = self.pick(&[0, -1, -7, i32::MIN, i32::MIN + 1]);
                if self.flag() {
                    (nothing, self.int())
                } else {
                    (self.int(), nothing)
                }
            }
            _ => (self.range(1, 40), self.range(1, 40)),
        }
    }

    /// The size of a device that keeps no pixels: small, or nothing. A clip
    /// path makes a mask that may be as large as the device is.
    fn device_size(&mut self) -> (i32, i32) {
        if self.one_in(4) {
            let nothing = self.pick(&[0, -1, -7, i32::MIN, i32::MIN + 1]);
            let other = if self.flag() {
                self.pick(&[0, -1, -7, i32::MIN, i32::MIN + 1])
            } else {
                self.range(-60, 60)
            };
            if self.flag() {
                (nothing, other)
            } else {
                (other, nothing)
            }
        } else {
            (self.range(0, 60), self.range(0, 60))
        }
    }

    /// As `size`, with small sizes that may be mirrored.
    fn stretch_size(&mut self) -> (i32, i32) {
        let (mut width, mut height) = self.size();
        if width.unsigned_abs() <= 40 && height.unsigned_abs() <= 40 {
            if self.one_in(4) {
                width = -width;
            }
            if self.one_in(4) {
                height = -height;
            }
        }
        (width, height)
    }
}

// ---------------------------------------------------------------------------
// Sources.

/// A bitmap of a random format with random pixels.
fn random_bitmap_of(rng: &mut Rng, format: DibFormat, width: i32, height: i32) -> DIBitmap {
    let mut bitmap = DIBitmap::new();
    if width <= 0 || height <= 0 || format == DibFormat::Invalid {
        // As large as a bitmap that has nothing.
        return bitmap;
    }
    if rng.one_in(5) {
        // Over a buffer with a pitch of its own.
        let bits = format.bpp() as usize * width as usize;
        let pitch = bits.div_ceil(8) + rng.below(6) as usize;
        let spare = rng.below(3) as usize;
        let buffer = rng.bytes(pitch * height as usize + spare);
        assert!(
            bitmap.create_with_buffer(width, height, format, buffer, pitch as u32),
            "{width}x{height} {format:?} pitch {pitch}"
        );
    } else {
        assert!(bitmap.create(width, height, format));
        let len = bitmap.writable_buffer().len();
        let bytes = rng.bytes(len);
        bitmap.writable_buffer().copy_from_slice(&bytes);
    }
    if matches!(format, DibFormat::Rgb1bpp | DibFormat::Rgb8bpp) && rng.flag() {
        let len = match rng.below(5) {
            0 => rng.below(4) as usize,
            1 => 300,
            _ => 1 << format.bpp(),
        };
        let palette = rng.palette(len);
        if rng.flag() {
            bitmap.set_palette(&palette);
        } else {
            bitmap.take_palette(palette);
        }
    }
    bitmap
}

fn random_bitmap(rng: &mut Rng) -> DIBitmap {
    let format = rng.format();
    let (width, height) = (rng.range(1, 24), rng.range(1, 24));
    random_bitmap_of(rng, format, width, height)
}

/// A source that does not keep its word: its scanlines may be shorter than
/// its pitch, or empty, its palette of any length, its pitch anything.
struct HostileDib {
    width: i32,
    height: i32,
    pitch: u32,
    format: DibFormat,
    palette: Vec<u32>,
    lines: Vec<Vec<u8>>,
}

impl HostileDib {
    fn new(rng: &mut Rng) -> Self {
        let format = rng.any_format();
        let (width, height) = if rng.one_in(8) {
            (rng.range(-2, 40), rng.range(-2, 40))
        } else {
            (rng.range(1, 24), rng.range(1, 24))
        };
        let row_bytes = (format.bpp().max(0) as usize * width.max(0) as usize).div_ceil(8);
        let pitch = match rng.below(6) {
            0 => 0,
            1 => rng.u32(),
            2 => row_bytes.saturating_sub(1) as u32,
            _ => (row_bytes.div_ceil(4) * 4) as u32,
        };
        let short = rng.below(4);
        let lines = (0..height.max(0) + 1)
            .map(|_| {
                let len = match short {
                    0 => row_bytes,
                    1 => row_bytes.div_ceil(4) * 4,
                    2 => rng.below(row_bytes as u32 + 2) as usize,
                    _ => {
                        if rng.one_in(3) {
                            0
                        } else {
                            row_bytes
                        }
                    }
                };
                rng.bytes(len)
            })
            .collect();
        let palette_len = match rng.below(6) {
            0 => 0,
            1 => 1,
            2 => rng.below(300) as usize,
            3 => 2,
            _ => {
                if format.bpp() <= 8 && !format.is_mask() {
                    1 << format.bpp()
                } else {
                    0
                }
            }
        };
        Self {
            width,
            height,
            pitch,
            format,
            palette: rng.palette(palette_len),
            lines,
        }
    }
}

impl DIBBase for HostileDib {
    fn width(&self) -> i32 {
        self.width
    }
    fn height(&self) -> i32 {
        self.height
    }
    fn pitch(&self) -> u32 {
        self.pitch
    }
    fn format(&self) -> DibFormat {
        self.format
    }
    fn palette(&self) -> PaletteSpan<'_> {
        self.palette.as_slice().into()
    }
    fn get_scanline(&self, line: i32) -> Scanline<'_> {
        match usize::try_from(line).ok().and_then(|l| self.lines.get(l)) {
            Some(line) => line.as_slice().into(),
            None => (&[] as &[u8]).into(),
        }
    }
}

/// A bitmap, or now and then a source that does not keep its word.
fn random_source(rng: &mut Rng) -> Box<dyn DIBBase> {
    if rng.one_in(4) {
        Box::new(HostileDib::new(rng))
    } else {
        Box::new(random_bitmap(rng))
    }
}

fn random_shared_source(rng: &mut Rng) -> DibSource {
    if rng.one_in(4) {
        Rc::new(HostileDib::new(rng))
    } else {
        Rc::new(random_bitmap(rng))
    }
}

/// Stops the work every few questions.
struct Pause {
    every: u32,
    asked: u32,
}

impl PauseIndicator for Pause {
    fn need_to_pause_now(&mut self) -> bool {
        self.asked += 1;
        self.every != 0 && self.asked.is_multiple_of(self.every)
    }
}

/// A destination of scanlines that takes anything and keeps nothing.
struct Sink {
    accept: bool,
}

impl ScanlineComposer for Sink {
    fn compose_scanline(&mut self, _line: i32, _scanline: &[u8]) {}
    fn set_info(&mut self, _: i32, _: i32, _: DibFormat, _: Vec<u32>) -> bool {
        self.accept
    }
}

// ---------------------------------------------------------------------------
// Paths and states.

fn random_path(rng: &mut Rng) -> Path {
    let mut path = Path::new();
    let count = match rng.below(40) {
        0..=2 => 0,
        3..=5 => 1,
        6 => rng.range(300, 1500),
        _ => rng.range(1, 14),
    };
    // A curve whose points are anywhere, or nowhere, is as many lines as a
    // curve can be, here as in the original: a path of hundreds of points
    // has none.
    let shape = if count > 14 { 2 } else { rng.below(6) };
    for i in 0..count {
        match shape {
            // A well-formed figure now and then.
            0 | 1 => {
                let type_ = if i == 0 || rng.one_in(9) {
                    PathPointType::Move
                } else if rng.one_in(4) {
                    PathPointType::Bezier
                } else {
                    PathPointType::Line
                };
                if type_ == PathPointType::Bezier {
                    for _ in 0..3 {
                        path.append_point(rng.point(), PathPointType::Bezier);
                    }
                } else {
                    path.append_point(rng.point(), type_);
                }
                if rng.one_in(6) {
                    path.close_path();
                }
            }
            2 => {
                let (p1, p2) = (rng.point(), rng.point());
                if rng.flag() {
                    path.append_line(p1, p2);
                } else {
                    path.append_rect(p1.x, p1.y, p2.x, p2.y);
                }
            }
            // Points of any type in any order.
            _ => {
                let type_ = rng.pick(&[
                    PathPointType::Line,
                    PathPointType::Bezier,
                    PathPointType::Move,
                ]);
                let point = PathPoint::new(rng.point(), type_, rng.one_in(5));
                if rng.flag() {
                    path.append_points(&[point]);
                } else {
                    path.points_mut().push(point);
                }
            }
        }
    }
    path
}

/// What a dash array may be. A dashed line costs as much as it has
/// dashes, and each of them as much as its caps have corners, here as in
/// the original: a line across the whole space that the device lets
/// through, in dashes of a tenth of a unit, takes its time, and that is not
/// what is tried here. The dashes of a line that is drawn are as long as
/// the matrix makes them; those of a line that is a clip path are not
/// scaled.
#[derive(Clone, Copy, PartialEq)]
enum Dashes {
    /// Anything: for a few short lines near the origin.
    Any,
    /// A solid line or dashes of millions of units: for lines of any
    /// length that are not made smaller.
    Long,
    /// A solid line, however it is scaled.
    Solid,
}

fn random_dashes(rng: &mut Rng, dashes: Dashes) -> Vec<f32> {
    let count = match rng.below(10) {
        0 => 0,
        1 => 1,
        2 => rng.range(1000, 5000),
        _ => rng.range(1, 6),
    };
    let mode = match dashes {
        Dashes::Any => rng.below(8),
        Dashes::Long => rng.below(4),
        Dashes::Solid => rng.below(3),
    };
    (0..count)
        .map(|i| match mode {
            // Nothing that has a length.
            0 => rng.pick(&[0.0, -0.0, -1.0, 1.0e-30, -3.4e38, 1.0e-45]),
            // Lengths that are no numbers, and others after them.
            1 if i == 0 => rng.pick(&[f32::NAN, f32::INFINITY, f32::NEG_INFINITY]),
            1 => rng.float(),
            2 => f32::NAN,
            // Long dashes.
            3 => rng.pick(&[1.0e6, 3.0e7, 1.0e12, 3.4e38, 2.5e30]),
            4 => 0.0,
            5 => rng.float(),
            6 => rng.pick(&[f32::NAN, -1.0, 0.0, 1.0e-30, 0.004, 0.11]),
            _ => rng.range(0, 400) as f32 / 32.0,
        })
        .collect()
}

/// A few short lines and curves near the origin.
fn calm_path(rng: &mut Rng) -> Path {
    let mut path = Path::new();
    let point = |rng: &mut Rng| {
        PointF::new(
            rng.range(-80, 80) as f32 / 8.0,
            rng.range(-80, 80) as f32 / 8.0,
        )
    };
    for i in 0..rng.range(0, 4) {
        match rng.below(6) {
            0 => {
                for _ in 0..3 {
                    path.append_point(point(rng), PathPointType::Bezier);
                }
            }
            1 => {
                let (p1, p2) = (point(rng), point(rng));
                path.append_rect(p1.x, p1.y, p2.x, p2.y);
            }
            2 => path.append_point(point(rng), PathPointType::Move),
            3 => path.close_path(),
            _ => {
                let type_ = if i == 0 {
                    PathPointType::Move
                } else {
                    PathPointType::Line
                };
                path.append_point(point(rng), type_);
            }
        }
    }
    path
}

/// A path to stroke, the matrix to do it with and the graph state: any of
/// each, but for the dashes, see `Dashes`.
fn stroke_scene(rng: &mut Rng) -> (Path, Option<Matrix>, GraphStateData) {
    match rng.below(8) {
        0..=3 => {
            let path = calm_path(rng);
            let matrix = (!rng.one_in(3)).then(|| rng.calm_matrix());
            (path, matrix, random_graph_state(rng, Dashes::Any))
        }
        4 => {
            let path = random_path(rng);
            let matrix = rng.giant_matrix();
            (path, Some(matrix), random_graph_state(rng, Dashes::Long))
        }
        5 => {
            let path = random_path(rng);
            let matrix = (!rng.one_in(3))
                .then(|| Matrix::new(1.0, 0.0, 0.0, 1.0, rng.mostly_tame(), rng.mostly_tame()));
            (path, matrix, random_graph_state(rng, Dashes::Long))
        }
        _ => {
            let path = random_path(rng);
            let matrix = match rng.below(4) {
                0 => None,
                1 => Some(rng.extreme_matrix()),
                _ => Some(rng.matrix()),
            };
            (path, matrix, random_graph_state(rng, Dashes::Solid))
        }
    }
}

fn random_graph_state(rng: &mut Rng, dashes: Dashes) -> GraphStateData {
    let mut state = GraphStateData::new();
    state.set_line_cap(rng.pick(&[LineCap::Butt, LineCap::Round, LineCap::Square]));
    state.set_line_join(rng.pick(&[LineJoin::Miter, LineJoin::Round, LineJoin::Bevel]));
    state.set_miter_limit(if rng.flag() { 10.0 } else { rng.float() });
    if rng.flag() {
        state.set_dash_array(random_dashes(rng, dashes));
        state.set_dash_phase(if rng.flag() { 0.0 } else { rng.float() });
    }
    // The round cap of a line that is thousands of pixels wide has
    // thousands of corners: short dashes do not come with such a width.
    let short_dashes = dashes == Dashes::Any
        && !state.dash_array().is_empty()
        && state.dash_array().iter().all(|dash| dash.is_finite());
    state.set_line_width(if rng.one_in(3) && !short_dashes {
        rng.float()
    } else {
        rng.range(0, 640) as f32 / 64.0
    });
    state
}

fn random_fill_options(rng: &mut Rng) -> FillRenderOptions {
    FillRenderOptions {
        fill_type: rng.pick(&[FillType::NoFill, FillType::EvenOdd, FillType::Winding]),
        adjust_stroke: rng.one_in(4),
        aliased_path: rng.one_in(4),
        full_cover: rng.one_in(4),
        rect_aa: rng.one_in(4),
        stroke: rng.one_in(4),
        stroke_text_mode: rng.one_in(8),
        text_mode: rng.one_in(8),
        zero_area: rng.one_in(4),
    }
}

fn random_color_value(rng: &mut Rng) -> Color {
    let mut color = match rng.below(6) {
        0 => Color::new(),
        1 => Color::make_transparent(),
        2 => Color::make_gray(rng.float()),
        3 => Color::make_rgb(rng.float(), rng.float(), rng.float()),
        4 => Color::make_cmyk(rng.float(), rng.float(), rng.float(), rng.float()),
        _ => Color::make_rgb_bytes(rng.int(), rng.int(), rng.int()),
    };
    if rng.one_in(4) {
        color.color1 = rng.range(0, 100) as f32 / 100.0;
        color.color2 = rng.range(0, 100) as f32 / 100.0;
    }
    color
}

// ---------------------------------------------------------------------------
// DIBitmap.

#[test]
fn bitmap_creation_never_panics() {
    let mut rng = Rng::new(1);
    for _ in 0..rounds(20000) {
        let format = rng.any_format();
        let (width, height) = rng.size();
        let mut bitmap = DIBitmap::new();
        if bitmap.create(width, height, format) {
            assert_eq!(
                bitmap.buffer().len(),
                bitmap.height() as usize * bitmap.pitch() as usize
            );
        } else {
            assert!(bitmap.buffer().is_empty());
        }
        let _ = DIBitmap::with_size(width, height, format);

        let pitch = match rng.below(4) {
            0 => 0,
            1 => rng.below(200),
            _ => rng.u32(),
        };
        let _ = DIBitmap::calculate_pitch_and_size(width, height, format, pitch);
        let _ = DIBitmap::calculate_pitch_and_size(rng.int(), rng.int(), format, pitch);
        let _ = calculate_pitch32(rng.int(), rng.int());
        let _ = calculate_pitch8(rng.u32(), rng.u32(), rng.int());
        let _ = calculate_pitch8(rng.below(40), rng.below(6), rng.int());

        // Over a buffer of any length, with any pitch.
        let mut bitmap = DIBitmap::new();
        let buffer = rng.bytes_below(600);
        let (width, height) = if rng.flag() {
            (rng.range(-2, 20), rng.range(-2, 20))
        } else {
            (rng.int(), rng.int())
        };
        let pitch = match rng.below(3) {
            0 => 0,
            1 => rng.below(100),
            _ => rng.u32(),
        };
        if bitmap.create_with_buffer(width, height, format, buffer, pitch) {
            exercise_bitmap(&mut rng, &mut bitmap, 4);
        }
        let _ = bitmap.take_buffer();
        exercise_bitmap(&mut rng, &mut bitmap, 2);
    }
}

/// `steps` calls of any of the methods of a bitmap.
fn exercise_bitmap(rng: &mut Rng, bitmap: &mut DIBitmap, steps: u32) {
    for _ in 0..steps {
        match rng.below(34) {
            0 => bitmap.clear(rng.color()),
            1 => {
                let source = random_source(rng);
                let (w, h) = (rng.mostly_small(-2, 30), rng.mostly_small(-2, 30));
                let (l, t) = (rng.mostly_small(-5, 20), rng.mostly_small(-5, 20));
                let _ = bitmap.transfer_bitmap(w, h, source.as_ref(), l, t);
            }
            2 | 3 => {
                let source = random_source(rng);
                let clip_rect = rng.rect();
                let clip_mask = random_bitmap_of_mask(rng);
                let _ = bitmap.composite_bitmap(
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-2, 30),
                    rng.mostly_small(-2, 30),
                    source.as_ref(),
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-5, 20),
                    rng.blend_mode(),
                    rng.flag().then_some(&clip_rect),
                    if rng.flag() { clip_mask.as_ref() } else { None },
                    rng.one_in(4),
                );
            }
            4 => {
                let source = random_source(rng);
                let _ = bitmap.composite_bitmap_simple(
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-2, 30),
                    rng.mostly_small(-2, 30),
                    source.as_ref(),
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-5, 20),
                    rng.blend_mode(),
                );
            }
            5 | 6 => {
                let mask = random_source(rng);
                let clip_rect = rng.rect();
                let clip_mask = random_bitmap_of_mask(rng);
                let _ = bitmap.composite_mask(
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-2, 30),
                    rng.mostly_small(-2, 30),
                    mask.as_ref(),
                    rng.color(),
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-5, 20),
                    rng.blend_mode(),
                    rng.flag().then_some(&clip_rect),
                    if rng.flag() { clip_mask.as_ref() } else { None },
                    rng.one_in(4),
                );
            }
            7 => {
                let mask = random_source(rng);
                let _ = bitmap.composite_mask_simple(
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-2, 30),
                    rng.mostly_small(-2, 30),
                    mask.as_ref(),
                    rng.color(),
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-5, 20),
                    rng.blend_mode(),
                );
            }
            8 | 9 => {
                let _ = bitmap.composite_rect(
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-2, 30),
                    rng.mostly_small(-2, 30),
                    rng.color(),
                );
            }
            10 => {
                let source = random_source(rng);
                bitmap.composite_one_bpp_mask(
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-2, 30),
                    rng.mostly_small(-2, 30),
                    source.as_ref(),
                    rng.mostly_small(-5, 20),
                    rng.mostly_small(-5, 20),
                );
            }
            11 => {
                let _ = bitmap.convert_format(rng.any_format());
            }
            12 => {
                let alpha = if rng.flag() {
                    rng.range(0, 64) as f32 / 64.0
                } else {
                    rng.float()
                };
                let _ = bitmap.multiply_alpha(alpha);
            }
            13 => {
                let mask = if rng.flag() {
                    DIBitmap::with_size(bitmap.width(), bitmap.height(), DibFormat::Mask8bpp)
                } else {
                    Some(random_bitmap(rng))
                };
                if let Some(mask) = mask {
                    let _ = bitmap.multiply_alpha_mask(&mask);
                }
            }
            14 => {
                let span = rng.bytes_below(300);
                let pitch = if rng.flag() { rng.below(40) } else { rng.u32() };
                bitmap.populate_8bpp_mask_from_1bpp_span(&span, pitch);
            }
            15 => {
                let span = rng.bytes_below(300);
                let pitch = if rng.flag() { rng.below(40) } else { rng.u32() };
                bitmap.populate_from_span(&span, pitch);
            }
            16 => bitmap.set_palette_argb(rng.mostly_small(-1, 257), rng.color()),
            17 => {
                let palette = rng.palette_below(300);
                bitmap.set_palette(&palette);
            }
            18 => {
                let palette = rng.palette_below(4);
                bitmap.take_palette(palette);
            }
            19 => bitmap.convert_color_scale(rng.flag()),
            20 => bitmap.set_red_from_alpha(),
            21 => bitmap.set_uniform_opaque_alpha(),
            22 => {
                let source = random_source(rng);
                let mut copy = DIBitmap::new();
                let _ = copy.copy(source.as_ref());
                let _ = bitmap.copy(source.as_ref());
            }
            23 => {
                let _ = bitmap.scanline(rng.int()).len();
                let _ = bitmap.writable_scanline(rng.int()).len();
                let _ = bitmap.palette_argb(rng.int());
                let _ = bitmap.as_dib().palette_argb(rng.int());
                let _ = bitmap.estimated_image_memory_burden();
                let _ = bitmap.as_dib().estimated_image_memory_burden();
                let _ = bitmap.as_dib().required_palette_size();
                let _ = bitmap.as_dib().is_opaque_image();
                let _ = bitmap.as_dib().is_premultiplied();
                let _ = bitmap.as_dib().get_buffer().len();
                let _ = bitmap.as_dib().get_scanline(rng.int()).len();
                let _ = bitmap.as_dib().skip_to_scanline(rng.int(), None);
                let _ = bitmap.palette_slice().len();
            }
            24 => {
                let (mut dl, mut dt, mut w, mut h) = (rng.int(), rng.int(), rng.int(), rng.int());
                let (mut sl, mut st) = (rng.int(), rng.int());
                let clip = rng.rect();
                let _ = bitmap.get_overlap_rect(
                    &mut dl,
                    &mut dt,
                    &mut w,
                    &mut h,
                    rng.int(),
                    rng.int(),
                    &mut sl,
                    &mut st,
                    rng.flag().then_some(&clip),
                );
            }
            25 => {
                let _ = bitmap.realize();
                let _ = bitmap.clone_alpha_mask();
            }
            26 => {
                let rect = rng.rect();
                let _ = bitmap.clip_to(&rect);
            }
            27 => {
                let _ = bitmap.convert_to(rng.any_format());
            }
            28 => {
                let _ = bitmap.swap_xy(rng.flag(), rng.flag());
            }
            29 | 30 => {
                let (width, height) = rng.stretch_size();
                let clip = rng.small_rect();
                let giant = width.unsigned_abs() > 40 || height.unsigned_abs() > 40;
                let clip = (giant || rng.flag()).then_some(&clip);
                let _ = bitmap.stretch_to(width, height, &rng.options(), clip);
            }
            31 => {
                let matrix = if rng.one_in(4) {
                    rng.giant_matrix()
                } else {
                    rng.small_matrix()
                };
                let _ = bitmap.transform_to(&matrix);
            }
            32 => {
                let _ = bitmap.take_buffer();
            }
            _ => {
                let _ = bitmap.create(rng.range(-1, 20), rng.range(-1, 20), rng.any_format());
            }
        }
    }
}

/// A mask to clip with: 8bpp as it should be, or anything.
fn random_bitmap_of_mask(rng: &mut Rng) -> Option<DIBitmap> {
    match rng.below(4) {
        0 => None,
        1 => Some(random_bitmap(rng)),
        _ => {
            let (width, height) = (rng.range(1, 24), rng.range(1, 24));
            Some(random_bitmap_of(rng, DibFormat::Mask8bpp, width, height))
        }
    }
}

#[test]
fn bitmap_methods_never_panic() {
    let mut rng = Rng::new(2);
    for _ in 0..rounds(20000) {
        let mut bitmap = random_bitmap(&mut rng);
        exercise_bitmap(&mut rng, &mut bitmap, 12);
    }
}

#[test]
fn dib_base_methods_never_panic() {
    let mut rng = Rng::new(3);
    for _ in 0..rounds(20000) {
        let source = random_source(&mut rng);
        let source: &dyn DIBBase = source.as_ref();
        match rng.below(9) {
            0 => {
                let _ = source.realize();
            }
            1 => {
                let rect = rng.rect();
                let _ = source.clip_to(&rect);
            }
            2 => {
                let _ = source.convert_to(rng.any_format());
            }
            3 => {
                let _ = source.swap_xy(rng.flag(), rng.flag());
            }
            4 => {
                let _ = source.clone_alpha_mask();
            }
            5 => {
                let (width, height) = rng.stretch_size();
                let clip = rng.small_rect();
                let giant = width.unsigned_abs() > 40 || height.unsigned_abs() > 40;
                let clip = (giant || rng.flag()).then_some(&clip);
                let _ = source.stretch_to(width, height, &rng.options(), clip);
            }
            6 => {
                let matrix = if rng.one_in(4) {
                    rng.giant_matrix()
                } else {
                    rng.small_matrix()
                };
                let _ = source.transform_to(&matrix);
            }
            7 => {
                // Into a buffer of any length, with any pitch.
                let mut dest = rng.bytes_below(3000);
                let pitch = if rng.one_in(4) {
                    rng.u32()
                } else {
                    rng.below(120)
                };
                let _ = convert_buffer(
                    rng.any_format(),
                    &mut dest,
                    pitch,
                    rng.mostly_small(-2, 30),
                    rng.mostly_small(-2, 30),
                    source,
                );
            }
            _ => {
                let _ = source.palette_argb(rng.int());
                let _ = source.required_palette_size();
                let _ = source.is_opaque_image();
                let _ = source.has_palette();
                let _ = source.estimated_image_memory_burden();
                let _ = source.bpp();
                let (mut dl, mut dt, mut w, mut h) = (rng.int(), rng.int(), rng.int(), rng.int());
                let (mut sl, mut st) = (rng.int(), rng.int());
                let clip = rng.rect();
                let _ = source.get_overlap_rect(
                    &mut dl,
                    &mut dt,
                    &mut w,
                    &mut h,
                    rng.int(),
                    rng.int(),
                    &mut sl,
                    &mut st,
                    rng.flag().then_some(&clip),
                );
            }
        }
    }
}

/// A bitmap shared as a device shares its own: as the source of an
/// operation on itself the borrow must not be taken twice.
#[test]
fn shared_bitmap_as_its_own_source_never_panics() {
    let mut rng = Rng::new(4);
    for _ in 0..rounds(8000) {
        let shared: BitmapRef = Rc::new(RefCell::new(random_bitmap(&mut rng)));
        let source: &dyn DIBBase = shared.as_ref();
        let _ = source.realize();
        let _ = source.clip_to(&rng.rect());
        let _ = source.convert_to(rng.any_format());
        let _ = source.swap_xy(rng.flag(), rng.flag());
        let _ = source.clone_alpha_mask();
        let _ = source.stretch_to(rng.range(-30, 30), rng.range(-30, 30), &rng.options(), None);
        let _ = source.transform_to(&rng.small_matrix());
        let _ = source.get_scanline(rng.int()).len();
        let _ = source.get_buffer().len();
        let _ = source.palette().len();
        let _ = source.palette_argb(rng.int());
        let _ = source.estimated_image_memory_burden();
    }
}

// ---------------------------------------------------------------------------
// The scanline compositor.

#[test]
fn scanline_compositor_never_panics() {
    let mut rng = Rng::new(5);
    for _ in 0..rounds(60000) {
        let dest_format = rng.any_format();
        let src_format = rng.any_format();
        let palette_len = match rng.below(5) {
            0 => 0,
            1 => rng.below(300) as usize,
            _ => 1usize << src_format.bpp().clamp(0, 8),
        };
        let palette = rng.palette(palette_len);
        let mut compositor = ScanlineCompositor::new();
        let ready = compositor.init(
            dest_format,
            src_format,
            &palette,
            rng.color(),
            rng.blend_mode(),
            rng.one_in(3),
        );

        let width = rng.mostly_small(-2, 24);
        let src_left = rng.mostly_small(-2, 24);
        // Rows that are long enough, or short, or empty.
        let room = |rng: &mut Rng, bytes_per_pixel: usize| -> usize {
            let full = width.clamp(0, 64) as usize * bytes_per_pixel + 4;
            match rng.below(4) {
                0 => rng.below(full as u32 + 1) as usize,
                1 => 0,
                _ => full,
            }
        };
        let mut dest = {
            let len = room(&mut rng, (dest_format.bpp().max(8) / 8) as usize);
            rng.bytes(len)
        };
        let src = {
            let len = room(&mut rng, (src_format.bpp().max(8) / 8) as usize);
            rng.bytes(len)
        };
        let clip = {
            let len = room(&mut rng, 1);
            rng.bytes(len)
        };
        let clip = rng.flag().then_some(clip.as_slice());

        // The entry point of the source format when the compositor is
        // ready, and now and then any of the four in any state.
        let entry = if ready && !rng.one_in(8) {
            match src_format {
                DibFormat::Bgr | DibFormat::Bgrx | DibFormat::Bgra => 0,
                DibFormat::Rgb1bpp | DibFormat::Rgb8bpp => 1,
                DibFormat::Mask8bpp => 2,
                DibFormat::Mask1bpp => 3,
                DibFormat::Invalid => rng.below(4),
            }
        } else {
            rng.below(4)
        };
        match entry {
            0 => compositor.composite_rgb_bitmap_line(&mut dest, &src, width, clip),
            1 => compositor.composite_pal_bitmap_line(&mut dest, &src, src_left, width, clip),
            2 => compositor.composite_byte_mask_line(&mut dest, &src, width, clip),
            _ => compositor.composite_bit_mask_line(&mut dest, &src, src_left, width, clip),
        }
    }
}

#[test]
fn blend_and_colour_helpers_never_panic() {
    let mut rng = Rng::new(6);
    for _ in 0..rounds(60000) {
        let _ = blend(rng.pick(&BlendMode::ALL), rng.int(), rng.int());
        let _ = blend(
            rng.pick(&BlendMode::ALL),
            rng.range(0, 255),
            rng.range(0, 255),
        );
        let _ = fxge::dib::fxsys_get_unsigned_alpha(rng.float());
        let _ = fxge::dib::alpha_merge(rng.range(0, 255), rng.range(0, 255), rng.range(0, 255));
        let _ = fxge::dib::fxrgb2gray(rng.range(0, 255), rng.range(0, 255), rng.range(0, 255));
        let _ = fxge::dib::alpha_and_color_ref_to_argb(rng.int(), rng.u32());
        let _ = fxge::dib::argb_encode(rng.u32(), rng.u32(), rng.u32(), rng.u32());
        let _ = fxge::dib::cmyk_encode(rng.u32(), rng.u32(), rng.u32(), rng.u32());
        let _ = fxge::dib::fxargb_mul_alpha(rng.u32(), rng.u32());
        let _ = fxge::dib::fxcmyk_todib(rng.u32());
        let _ = fxge::dib::fxargb_tobgrorderdib(rng.u32());
        let _ = fxge::dib::argb_to_alpha_and_color_ref(rng.u32());

        // The helpers that read and write pixels, on slices of any length.
        let mut bytes = rng.bytes_below(6);
        let _ = fxge::dib::fxargb_get_dib(&bytes);
        fxge::dib::fxargb_set_dib(&mut bytes, rng.u32());
        let src = rng.bytes_below(6);
        fxge::dib::reverse_copy_3_bytes(&mut bytes, &src);

        let _ = adobe_cmyk_to_standard_rgb(
            rng.u32() as u8,
            rng.u32() as u8,
            rng.u32() as u8,
            rng.u32() as u8,
        );
        let _ = adobe_cmyk_to_standard_rgb_f(rng.float(), rng.float(), rng.float(), rng.float());

        let color = random_color_value(&mut rng);
        let other = random_color_value(&mut rng);
        let _ = color == other;
        let _ = color.to_fx_color(rng.int());
        let _ = Color::from_color_ref(rng.u32());
        let converted = color.convert_color_type(rng.pick(&[
            ColorType::Transparent,
            ColorType::Gray,
            ColorType::Rgb,
            ColorType::Cmyk,
        ]));
        let _ = converted.to_fx_color(rng.range(0, 255));
        let _ = color / rng.float();
        let _ = color - rng.float();
    }
}

// ---------------------------------------------------------------------------
// Stretching and transforming.

#[test]
fn weight_table_never_panics() {
    let mut rng = Rng::new(7);
    for _ in 0..rounds(20000) {
        let mut table = WeightTable::new();
        // The range of destination pixels stays short: the table is as
        // large as the range and the scale ask for.
        let (dest_len, src_len) = if rng.one_in(3) {
            (rng.int(), rng.int())
        } else {
            (rng.range(-60, 60), rng.range(-60, 60))
        };
        let dest_min = rng.mostly_small(-5, 40);
        let dest_max = dest_min.wrapping_add(rng.range(-3, 40));
        let src_min = rng.mostly_small(-5, 40);
        let src_max = rng.mostly_small(-5, 60);
        // A source of some millions of pixels for each destination pixel
        // makes a table of hundreds of megabytes, as it does in the
        // original; that is not what is tried here.
        let scale = i64::from(src_len).unsigned_abs() / i64::from(dest_len).unsigned_abs().max(1);
        if scale > 4096 {
            continue;
        }
        if table.calculate_weights(
            dest_len,
            dest_min,
            dest_max,
            src_len,
            src_min,
            src_max,
            &rng.options(),
        ) {
            for _ in 0..6 {
                if let Some(weights) = table.get_pixel_weight(rng.mostly_small(-5, 45)) {
                    let _ = weights.get_src_start();
                    let _ = weights.get_weights().len();
                }
            }
        }
        let _ = table.get_pixel_weight(rng.int());
    }
}

#[test]
fn stretching_never_panics() {
    let mut rng = Rng::new(8);
    for _ in 0..rounds(20000) {
        let (dest_width, dest_height) = rng.stretch_size();
        let clip = if rng.one_in(8) {
            rng.rect()
        } else {
            rng.small_rect()
        };
        // A rectangle of any size is only asked of an engine that gives its
        // lines to a destination that keeps nothing.
        let small_clip =
            clip.valid() && (0..=64).contains(&clip.width()) && (0..=64).contains(&clip.height());
        let options = rng.options();
        let mut pause = Pause {
            every: rng.below(4),
            asked: 0,
        };

        match rng.below(4) {
            0 if small_clip => {
                let dest_format = rng.any_format();
                let mut engine = StretchEngine::new(
                    dest_format,
                    dest_width,
                    dest_height,
                    &clip,
                    random_shared_source(&mut rng),
                    &options,
                );
                let mut sink = Sink { accept: true };
                if rng.flag() {
                    let mut guard = 0;
                    while engine.continue_(&mut sink, Some(&mut pause)) && guard < 10_000 {
                        guard += 1;
                    }
                } else {
                    let _ = engine.start_stretch_horz();
                    let _ = engine.continue_stretch_horz(None);
                    engine.stretch_vert(&mut sink);
                }
                let _ = engine.weight_table().get_pixel_weight(rng.int());
            }
            1 if small_clip => {
                let mut stretcher = ImageStretcher::new(
                    random_shared_source(&mut rng),
                    dest_width,
                    dest_height,
                    clip,
                    options,
                );
                let mut storer = BitmapStorer::new();
                if stretcher.start(&mut storer) {
                    let mut guard = 0;
                    while stretcher.continue_(&mut storer, Some(&mut pause)) && guard < 10_000 {
                        guard += 1;
                    }
                }
                let _ = storer.bitmap().map(DIBitmap::width);
                let _ = storer.detach();
            }
            _ => {
                let mut stretcher = ImageStretcher::new(
                    random_shared_source(&mut rng),
                    dest_width,
                    dest_height,
                    if small_clip { clip } else { rng.unmade_rect() },
                    options,
                );
                let mut sink = Sink {
                    accept: !rng.one_in(8),
                };
                if small_clip && stretcher.start(&mut sink) {
                    let mut guard = 0;
                    while stretcher.continue_(&mut sink, Some(&mut pause)) && guard < 10_000 {
                        guard += 1;
                    }
                } else if !small_clip {
                    // Never started, or started with a rectangle that has
                    // to be refused or is clipped by the engine itself.
                    let _ = stretcher.continue_(&mut sink, None);
                }
                let _ = stretcher.source().width();
            }
        }
    }
}

#[test]
fn bitmap_storer_never_panics() {
    let mut rng = Rng::new(9);
    for _ in 0..rounds(12000) {
        let mut storer = BitmapStorer::new();
        for _ in 0..4 {
            match rng.below(4) {
                0 => {
                    let (width, height) = rng.size();
                    let palette = rng.palette_below(300);
                    let _ = storer.set_info(width, height, rng.any_format(), palette);
                }
                1 => {
                    let line = rng.bytes_below(200);
                    storer.compose_scanline(rng.mostly_small(-2, 40), &line);
                }
                2 => storer.replace(rng.flag().then(|| random_bitmap(&mut rng))),
                _ => {
                    let _ = storer.detach();
                }
            }
        }
    }
}

#[test]
fn transforming_never_panics() {
    let mut rng = Rng::new(10);
    for _ in 0..rounds(20000) {
        let clip = rng.small_rect();
        // Without a clip the result is as large as the matrix makes it.
        let (matrix, clip) = match rng.below(4) {
            0 => (rng.small_matrix(), None),
            1 => (rng.giant_matrix(), None),
            2 => (rng.image_matrix(), Some(&clip)),
            _ => (rng.small_matrix(), Some(&clip)),
        };
        let mut transformer =
            ImageTransformer::new(random_shared_source(&mut rng), &matrix, rng.options(), clip);
        let mut pause = Pause {
            every: rng.below(4),
            asked: 0,
        };
        if rng.one_in(8) {
            // Asked for the result before the work is done.
            let _ = transformer.detach_bitmap();
        }
        let mut guard = 0;
        while transformer.continue_(Some(&mut pause)) && guard < 10_000 {
            guard += 1;
        }
        let _ = transformer.result().width();
        let _ = transformer.detach_bitmap();
        let _ = transformer.continue_(None);
    }
}

// ---------------------------------------------------------------------------
// Paths, states.

#[test]
fn paths_never_panic() {
    let mut rng = Rng::new(11);
    for _ in 0..rounds(20000) {
        let mut path = random_path(&mut rng);
        let count = path.points().len();
        for _ in 0..6 {
            match rng.below(14) {
                0 => {
                    let _ = path.get_bounding_box();
                }
                1 => {
                    let _ = path.get_bounding_box_for_stroke_path(rng.float(), rng.float());
                    let _ = path.get_bounding_box_for_stroke_path(
                        rng.range(0, 640) as f32 / 64.0,
                        rng.range(0, 640) as f32 / 64.0,
                    );
                }
                2 => {
                    let _ = path.is_rect();
                    let _ = path.get_rect_opposite_corner();
                }
                3 => {
                    let matrix = rng.matrix();
                    let _ = path.get_rect(rng.flag().then_some(&matrix));
                }
                4 => path.transform(&rng.matrix()),
                5 => {
                    let other = random_path(&mut rng);
                    let matrix = rng.matrix();
                    path.append(&other, rng.flag().then_some(&matrix));
                }
                6 => path.close_path(),
                7 => path.append_float_rect(&rng.float_rect()),
                8 => {
                    let (p1, p2) = (rng.point(), rng.point());
                    path.append_line(p1, p2);
                }
                9 => {
                    // Any index, the ones the path does not have included.
                    let index = if rng.flag() {
                        rng.below(count as u32 + 3) as usize
                    } else {
                        rng.u32() as usize
                    };
                    let _ = path.get_type(index);
                    let _ = path.is_closing_figure(index);
                    let _ = path.get_point(index);
                }
                10 => {
                    if rng.one_in(4) {
                        path.clear();
                    }
                }
                11 => {
                    let _ = path.clone() == path;
                    for point in path.points() {
                        let _ = point.is_type_and_open(PathPointType::Line);
                    }
                }
                12 => {
                    // Rectangles as they are written, and almost so.
                    let mut rect = Path::new();
                    rect.append_rect(
                        rng.mostly_tame(),
                        rng.mostly_tame(),
                        rng.mostly_tame(),
                        rng.mostly_tame(),
                    );
                    if rng.flag() {
                        let len = rect.points().len();
                        let at = rng.below(len as u32) as usize;
                        match rng.below(3) {
                            0 => {
                                rect.points_mut().remove(at);
                            }
                            1 => rect.points_mut()[at].point = rng.point(),
                            _ => rect.points_mut()[at].close_figure = rng.flag(),
                        }
                    }
                    let matrix = rng.matrix();
                    let _ = rect.is_rect();
                    let _ = rect.get_rect(rng.flag().then_some(&matrix));
                    let _ = rect.get_rect_opposite_corner();
                }
                _ => {
                    let points: Vec<PathPoint> = path.points().to_vec();
                    path.append_points(&points);
                }
            }
        }
    }
}

#[test]
fn graph_states_never_panic() {
    let mut rng = Rng::new(12);
    for _ in 0..rounds(12000) {
        let data = random_graph_state(&mut rng, Dashes::Any);
        let _ = data.clone() == data;
        let _ = (
            data.line_cap(),
            data.line_join(),
            data.miter_limit(),
            data.line_width(),
            data.dash_phase(),
            data.dash_array().len(),
        );

        let mut state = GraphState::new();
        let _ = (
            state.line_dash_array(),
            state.line_dash_size(),
            state.line_dash_phase(),
            state.line_width(),
            state.line_cap(),
            state.line_join(),
            state.miter_limit(),
            state.object().is_some(),
        );
        for _ in 0..6 {
            match rng.below(8) {
                0 => state.emplace(),
                1 => state.set_line_dash(random_dashes(&mut rng, Dashes::Any), rng.float()),
                2 => state.set_line_dash_phase(rng.float()),
                3 => state.set_line_width(rng.float()),
                4 => state.set_line_cap(rng.pick(&[LineCap::Butt, LineCap::Round])),
                5 => state.set_line_join(rng.pick(&[LineJoin::Miter, LineJoin::Bevel])),
                6 => state.set_miter_limit(rng.float()),
                _ => {
                    let copy = state.clone();
                    state.set_line_width(rng.float());
                    let _ = copy.line_width();
                }
            }
        }
        let _ = (state.line_dash_array(), state.line_dash_size());
    }
}

// ---------------------------------------------------------------------------
// The clip region.

#[test]
fn clip_region_never_panics() {
    let mut rng = Rng::new(13);
    for _ in 0..rounds(20000) {
        let (width, height) = if rng.one_in(4) {
            (rng.int(), rng.int())
        } else {
            (rng.range(0, 40), rng.range(0, 40))
        };
        let mut clip = AggClipRgn::new(width, height);
        for _ in 0..5 {
            if rng.flag() {
                let rect = rng.rect();
                clip.intersect_rect(&rect);
            } else {
                // A mask as the device makes it, or any bitmap.
                let mask = if rng.one_in(4) {
                    random_bitmap(&mut rng)
                } else {
                    let (w, h) = (rng.range(1, 30), rng.range(1, 30));
                    random_bitmap_of(&mut rng, DibFormat::Mask8bpp, w, h)
                };
                // The mask of a region is as large as what the region and
                // the mask have in common, which is all of a large region
                // for a mask whose right edge is past `i32::MAX`.
                let (left, top) = if width.unsigned_abs() > 64 || height.unsigned_abs() > 64 {
                    (rng.range(-10, 30), rng.range(-10, 30))
                } else {
                    (rng.mostly_small(-10, 30), rng.mostly_small(-10, 30))
                };
                clip.intersect_mask(left, top, Rc::new(mask));
            }
            let _ = clip.get_box().width();
            let _ = clip.get_mask().map(|mask| mask.width());
            let _ = clip.clone().get_box().is_empty();
        }
    }
}

// ---------------------------------------------------------------------------
// The devices.

/// A bitmap that a device can draw on.
fn device_bitmap(rng: &mut Rng) -> BitmapRef {
    let format = rng.pick(&[
        DibFormat::Rgb8bpp,
        DibFormat::Bgr,
        DibFormat::Bgrx,
        DibFormat::Mask8bpp,
        DibFormat::Bgra,
        DibFormat::Bgra,
        DibFormat::Bgrx,
    ]);
    let (width, height) = (rng.range(1, 40), rng.range(1, 40));
    Rc::new(RefCell::new(random_bitmap_of(rng, format, width, height)))
}

/// A backdrop for a device: none, one of the size of the device, the
/// bitmap of the device itself, or any other.
fn backdrop_for(rng: &mut Rng, bitmap: &BitmapRef) -> Option<BitmapRef> {
    match rng.below(8) {
        0 => Some(Rc::clone(bitmap)),
        1 => {
            let (format, width, height) = {
                let bitmap = bitmap.borrow();
                (bitmap.format(), bitmap.width(), bitmap.height())
            };
            Some(Rc::new(RefCell::new(random_bitmap_of(
                rng, format, width, height,
            ))))
        }
        2 => Some(Rc::new(RefCell::new(random_bitmap(rng)))),
        _ => None,
    }
}

/// An image for a device: a bitmap, a source that does not keep its word,
/// or the bitmap or the backdrop of the device itself.
fn image_for(rng: &mut Rng, bitmap: Option<&BitmapRef>, backdrop: Option<&BitmapRef>) -> DibSource {
    match (rng.below(8), bitmap, backdrop) {
        (0, Some(bitmap), _) => Rc::clone(bitmap) as DibSource,
        (1, _, Some(backdrop)) => Rc::clone(backdrop) as DibSource,
        _ => random_shared_source(rng),
    }
}

/// A mask for a device: 8bpp or 1bpp as it should be, or any source.
fn mask_for(rng: &mut Rng, bitmap: Option<&BitmapRef>) -> DibSource {
    match rng.below(6) {
        0 => image_for(rng, bitmap, None),
        _ => {
            let format = rng.pick(&[DibFormat::Mask8bpp, DibFormat::Mask1bpp]);
            let (width, height) = (rng.range(1, 24), rng.range(1, 24));
            Rc::new(random_bitmap_of(rng, format, width, height))
        }
    }
}

/// Every method of a driver, in any order, `steps` times.
fn exercise_driver(
    rng: &mut Rng,
    driver: &mut dyn RenderDeviceDriver,
    bitmap: Option<&BitmapRef>,
    backdrop: Option<&BitmapRef>,
    steps: u32,
) {
    let mut continuations: Vec<Box<dyn Continuation>> = Vec::new();
    for _ in 0..steps {
        match rng.below(26) {
            0 => driver.save_state(),
            1 | 2 => driver.restore_state(rng.flag()),
            3 => driver.set_base_clip(&rng.rect()),
            4 | 5 => {
                let path = random_path(rng);
                let matrix = rng.matrix();
                let _ = driver.set_clip_path_fill(
                    &path,
                    (!rng.one_in(3)).then_some(&matrix),
                    &random_fill_options(rng),
                );
            }
            6 => {
                let (path, matrix, state) = stroke_scene(rng);
                let matrix = matrix.as_ref();
                let _ =
                    driver.set_clip_path_stroke(&path, matrix, (!rng.one_in(6)).then_some(&state));
            }
            7..=10 => {
                let (path, matrix, state) = stroke_scene(rng);
                let matrix = matrix.as_ref();
                let _ = driver.draw_path(
                    &path,
                    matrix,
                    (!rng.one_in(3)).then_some(&state),
                    rng.color(),
                    rng.color(),
                    rng.one_in(4),
                    &random_fill_options(rng),
                );
            }
            11 => {
                let _ = driver.fill_rect(&rng.rect(), rng.color());
            }
            12 => {
                let _ = driver.draw_cosmetic_line(rng.point(), rng.point(), rng.color());
            }
            13 => {
                let mut dest = random_bitmap(rng);
                let _ = driver.get_dibits(&mut dest, rng.mostly_small(-10, 40), rng.int());
                let mut dest = DIBitmap::new();
                let _ = driver.get_dibits(&mut dest, rng.int(), rng.mostly_small(-10, 40));
            }
            14 | 15 => {
                let image = if rng.flag() {
                    image_for(rng, bitmap, backdrop)
                } else {
                    mask_for(rng, bitmap)
                };
                let _ = driver.set_dibits(
                    image.as_ref(),
                    rng.color(),
                    &rng.rect(),
                    rng.mostly_small(-10, 40),
                    rng.mostly_small(-10, 40),
                    rng.blend_mode(),
                );
            }
            16 | 17 => {
                let image = if rng.flag() {
                    image_for(rng, bitmap, backdrop)
                } else {
                    mask_for(rng, bitmap)
                };
                let (width, height) = rng.stretch_size();
                // As large as a device is: the image is made for all of
                // the rectangle, as it is in the original.
                let clip = rng.small_rect();
                let _ = driver.stretch_dibits(
                    image.as_ref(),
                    rng.color(),
                    rng.mostly_small(-10, 40),
                    rng.mostly_small(-10, 40),
                    width,
                    height,
                    (!rng.one_in(4)).then_some(&clip),
                    &rng.options(),
                    rng.blend_mode(),
                );
            }
            18 | 19 => {
                let image = if rng.flag() {
                    image_for(rng, bitmap, backdrop)
                } else {
                    mask_for(rng, bitmap)
                };
                let alpha = if rng.one_in(3) {
                    rng.float()
                } else {
                    rng.range(0, 64) as f32 / 64.0
                };
                let started = driver.start_dibits(
                    image,
                    alpha,
                    rng.color(),
                    &rng.image_matrix(),
                    &rng.options(),
                    rng.blend_mode(),
                );
                if let Some(continuation) = started.continuation {
                    continuations.push(continuation);
                }
            }
            20 | 21 => {
                // Any continuation, the finished ones and those of
                // another kind included.
                let mut pause = Pause {
                    every: rng.below(3),
                    asked: 0,
                };
                if rng.one_in(6) {
                    let mut foreign = ForeignContinuation;
                    let _ = driver.continue_dibits(&mut foreign, None);
                } else if !continuations.is_empty() {
                    let at = rng.below(continuations.len() as u32) as usize;
                    let mut guard = 0;
                    while driver.continue_dibits(continuations[at].as_mut(), Some(&mut pause))
                        && guard < 2000
                        && rng.flag()
                    {
                        guard += 1;
                    }
                    if rng.one_in(3) {
                        continuations.swap_remove(at);
                    }
                }
            }
            22 => {
                let alpha = if rng.flag() {
                    rng.float()
                } else {
                    rng.range(0, 64) as f32 / 64.0
                };
                let _ = driver.multiply_alpha(alpha);
            }
            23 => {
                let mask = match rng.below(3) {
                    0 => Some(random_bitmap(rng)),
                    _ => DIBitmap::with_size(
                        driver.get_pixel_width(),
                        driver.get_pixel_height(),
                        DibFormat::Mask8bpp,
                    ),
                };
                if let Some(mask) = mask {
                    let _ = driver.multiply_alpha_mask(&mask);
                }
            }
            24 => driver.clear(rng.color()),
            _ => {
                let _ = (
                    driver.get_device_type(),
                    driver.render_cap_get_bits(),
                    driver.render_cap_alpha_image(),
                    driver.render_cap_blend_mode(),
                    driver.render_cap_soft_clip(),
                    driver.render_cap_alpha_output(),
                    driver.render_cap_byte_mask_output(),
                    driver.get_pixel_width(),
                    driver.get_pixel_height(),
                    driver.get_bits_per_pixel(),
                    driver.get_clip_box(),
                    driver.get_back_drop().is_some(),
                    driver.get_driver_type(),
                );
            }
        }
    }
    // What was started and never finished.
    for continuation in &mut continuations {
        let mut guard = 0;
        while driver.continue_dibits(continuation.as_mut(), None) && guard < 2000 {
            guard += 1;
        }
    }
}

/// A continuation that no driver made.
struct ForeignContinuation;

impl Continuation for ForeignContinuation {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[test]
fn agg_driver_never_panics() {
    let mut rng = Rng::new(14);
    for _ in 0..rounds(6000) {
        let bitmap = device_bitmap(&mut rng);
        let backdrop = backdrop_for(&mut rng, &bitmap);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), rng.one_in(3), backdrop.clone());
        exercise_driver(&mut rng, &mut driver, Some(&bitmap), backdrop.as_ref(), 14);
    }
}

/// The driver refuses a bitmap that it cannot draw on, or draws nothing on
/// it: it does not stop the program.
#[test]
fn agg_driver_on_any_bitmap_never_panics() {
    let mut rng = Rng::new(15);
    for _ in 0..rounds(6000) {
        let bitmap: BitmapRef = Rc::new(RefCell::new(match rng.below(4) {
            0 => DIBitmap::new(),
            _ => random_bitmap(&mut rng),
        }));
        let backdrop = backdrop_for(&mut rng, &bitmap);
        let mut driver = AggDeviceDriver::new(Rc::clone(&bitmap), rng.one_in(3), backdrop.clone());
        exercise_driver(&mut rng, &mut driver, Some(&bitmap), backdrop.as_ref(), 8);
        // The bitmap changes under the driver.
        if rng.one_in(3) {
            *bitmap.borrow_mut() = random_bitmap(&mut rng);
            exercise_driver(&mut rng, &mut driver, Some(&bitmap), backdrop.as_ref(), 6);
        }
    }
}

#[test]
fn display_list_driver_never_panics() {
    let mut rng = Rng::new(16);
    for _ in 0..rounds(6000) {
        let (width, height) = rng.device_size();
        let mut driver = DisplayListDeviceDriver::new(width, height);
        let list = driver.shared_display_list();
        exercise_driver(&mut rng, &mut driver, None, None, 12);
        let _ = driver.display_list().len();
        let _ = list.display_list().len();
        if rng.flag() {
            driver.clear_display_list();
        } else {
            list.clear_display_list();
        }
    }
}

/// A path that is filled and stroked at once, with a stroke that is not
/// opaque, is drawn in a bitmap of its own that is as large as the path
/// is, wherever the device is, as in the original. Whether that bitmap is
/// small, or so large that it is not made.
fn fill_and_stroke_stays_small(
    path: &Path,
    matrix: Option<&Matrix>,
    state: Option<&GraphStateData>,
) -> bool {
    let mut bbox = match state {
        Some(state) => {
            path.get_bounding_box_for_stroke_path(state.line_width(), state.miter_limit())
        }
        None => path.get_bounding_box(),
    };
    if let Some(matrix) = matrix {
        bbox = matrix.transform_rect(&bbox);
    }
    let rect = bbox.get_outer_rect();
    if !rect.valid() {
        return true;
    }
    let pixels = i64::from(rect.width()) * i64::from(rect.height());
    pixels <= 256 * 256 || pixels >= 1 << 31
}

/// A rectangle whose outline is drawn in short dashes and the matrix to do
/// it with: a small rectangle, or any with a matrix that makes the dashes
/// long or the line solid.
fn dashed_rect_scene(rng: &mut Rng) -> (Matrix, FloatRect) {
    if rng.one_in(4) {
        return (rng.extreme_matrix(), rng.float_rect());
    }
    let coord = |rng: &mut Rng| rng.range(-80, 240) as f32 / 8.0;
    let rect = FloatRect::new(coord(rng), coord(rng), coord(rng), coord(rng));
    (rng.calm_matrix(), rect)
}

/// Every method of a render device, in any order, `steps` times.
fn exercise_device(
    rng: &mut Rng,
    device: &mut RenderDevice,
    bitmap: Option<&BitmapRef>,
    backdrop: Option<&BitmapRef>,
    steps: u32,
) {
    let mut continuations: Vec<Box<dyn Continuation>> = Vec::new();
    for _ in 0..steps {
        match rng.below(44) {
            0 => device.save_state(),
            1 | 2 => device.restore_state(rng.flag()),
            3 => device.set_base_clip(&rng.rect()),
            4 => {
                let _ = device.set_clip_rect(&rng.rect());
            }
            5 | 6 => {
                let path = random_path(rng);
                let matrix = rng.matrix();
                let _ = device.set_clip_path_fill(
                    &path,
                    (!rng.one_in(3)).then_some(&matrix),
                    &random_fill_options(rng),
                );
            }
            7 => {
                let (path, matrix, state) = stroke_scene(rng);
                let matrix = matrix.as_ref();
                let _ =
                    device.set_clip_path_stroke(&path, matrix, (!rng.one_in(6)).then_some(&state));
            }
            8..=13 => {
                let (path, matrix, state) = stroke_scene(rng);
                let matrix = matrix.as_ref();
                let state = (!rng.one_in(3)).then_some(&state);
                let mut options = random_fill_options(rng);
                if !fill_and_stroke_stays_small(&path, matrix, state) {
                    options.stroke = false;
                }
                let _ = device.draw_path(&path, matrix, state, rng.color(), rng.color(), &options);
            }
            14 => {
                let _ = device.fill_rect(&rng.rect(), rng.color());
            }
            15 => {
                let mut dest = random_bitmap(rng);
                let _ = device.get_dibits(&mut dest, rng.mostly_small(-10, 40), rng.int());
                let mut dest = DIBitmap::new();
                let (width, height) = rng.size();
                let _ = device.create_compatible_bitmap(&mut dest, width, height);
                let mut dest = DIBitmap::new();
                let _ = device.create_compatible_bitmap(
                    &mut dest,
                    rng.range(-1, 30),
                    rng.range(-1, 30),
                );
                let _ = device.get_dibits(&mut dest, rng.int(), rng.mostly_small(-10, 40));
            }
            16 | 17 => {
                let image = image_for(rng, bitmap, backdrop);
                let (left, top) = (rng.mostly_small(-10, 40), rng.mostly_small(-10, 40));
                let _ = if rng.flag() {
                    device.set_dibits(image.as_ref(), left, top)
                } else {
                    device.set_dibits_with_blend(image.as_ref(), left, top, rng.blend_mode())
                };
            }
            18 | 19 => {
                let image = image_for(rng, bitmap, backdrop);
                let (left, top) = (rng.mostly_small(-10, 40), rng.mostly_small(-10, 40));
                let (width, height) = rng.stretch_size();
                let _ = if rng.flag() {
                    device.stretch_dibits(image.as_ref(), left, top, width, height)
                } else {
                    device.stretch_dibits_with_flags_and_blend(
                        image.as_ref(),
                        left,
                        top,
                        width,
                        height,
                        &rng.options(),
                        rng.blend_mode(),
                    )
                };
            }
            20 => {
                let mask = mask_for(rng, bitmap);
                let _ = device.set_bit_mask(
                    mask.as_ref(),
                    rng.mostly_small(-10, 40),
                    rng.mostly_small(-10, 40),
                    rng.color(),
                );
            }
            21 | 22 => {
                let mask = mask_for(rng, bitmap);
                let (left, top) = (rng.mostly_small(-10, 40), rng.mostly_small(-10, 40));
                let (width, height) = rng.stretch_size();
                let _ = if rng.flag() {
                    device.stretch_bit_mask(mask.as_ref(), left, top, width, height, rng.color())
                } else {
                    device.stretch_bit_mask_with_flags(
                        mask.as_ref(),
                        left,
                        top,
                        width,
                        height,
                        rng.color(),
                        &rng.options(),
                    )
                };
            }
            23..=25 => {
                let image = if rng.flag() {
                    image_for(rng, bitmap, backdrop)
                } else {
                    mask_for(rng, bitmap)
                };
                let alpha = if rng.one_in(3) {
                    rng.float()
                } else {
                    rng.range(0, 64) as f32 / 64.0
                };
                let started = if rng.flag() {
                    device.start_dibits(
                        image,
                        alpha,
                        rng.color(),
                        &rng.image_matrix(),
                        &rng.options(),
                    )
                } else {
                    device.start_dibits_with_blend(
                        image,
                        alpha,
                        rng.color(),
                        &rng.image_matrix(),
                        &rng.options(),
                        rng.blend_mode(),
                    )
                };
                if let Some(continuation) = started.continuation {
                    continuations.push(continuation);
                }
            }
            26 | 27 => {
                let mut pause = Pause {
                    every: rng.below(3),
                    asked: 0,
                };
                if rng.one_in(6) {
                    let mut foreign = ForeignContinuation;
                    let _ = device.continue_dibits(&mut foreign, None);
                } else if !continuations.is_empty() {
                    let at = rng.below(continuations.len() as u32) as usize;
                    let mut guard = 0;
                    while device.continue_dibits(continuations[at].as_mut(), Some(&mut pause))
                        && guard < 2000
                        && rng.flag()
                    {
                        guard += 1;
                    }
                    if rng.one_in(3) {
                        continuations.swap_remove(at);
                    }
                }
            }
            28 => {
                let matrix = rng.matrix();
                device.draw_fill_rect(
                    (!rng.one_in(3)).then_some(&matrix),
                    &rng.float_rect(),
                    rng.color(),
                );
            }
            29 => {
                let points: Vec<PointF> = (0..rng.below(8)).map(|_| rng.point()).collect();
                device.draw_fill_area(&rng.matrix(), &points, rng.color());
            }
            30 => device.draw_stroke_rect(
                &rng.matrix(),
                &rng.float_rect(),
                rng.color(),
                rng.mostly_tame(),
            ),
            31 => {
                let matrix = rng.matrix();
                device.draw_stroke_line(
                    (!rng.one_in(3)).then_some(&matrix),
                    rng.point(),
                    rng.point(),
                    rng.color(),
                    rng.mostly_tame(),
                );
            }
            32 => {
                let matrix = rng.matrix();
                device.draw_fill_rect_with_color(
                    (!rng.one_in(3)).then_some(&matrix),
                    &rng.float_rect(),
                    &random_color_value(rng),
                    rng.mostly_small(0, 255),
                );
            }
            33 => {
                // A shadow is drawn line by line: the rectangle stays
                // small, the grays are anything.
                let left = rng.range(-20, 40) as f32;
                let bottom = rng.range(-20, 40) as f32;
                let rect = FloatRect::new(
                    left,
                    bottom,
                    left + rng.range(-5, 60) as f32 / 2.0,
                    bottom + rng.range(-5, 60) as f32 / 2.0,
                );
                device.draw_shadow(
                    &rng.small_matrix(),
                    &rect,
                    rng.mostly_small(0, 255),
                    rng.mostly_small(0, 255),
                    rng.mostly_small(0, 255),
                );
            }
            34 | 35 => {
                let style = rng.pick(&[
                    BorderStyle::Solid,
                    BorderStyle::Dash,
                    BorderStyle::Beveled,
                    BorderStyle::Inset,
                    BorderStyle::Underline,
                ]);
                // A dashed border is of dashes of three units.
                let (matrix, rect) = if style == BorderStyle::Dash {
                    dashed_rect_scene(rng)
                } else {
                    (rng.matrix(), rng.float_rect())
                };
                device.draw_border(
                    (!rng.one_in(3)).then_some(&matrix),
                    &rect,
                    rng.mostly_tame(),
                    &random_color_value(rng),
                    &random_color_value(rng),
                    &random_color_value(rng),
                    style,
                    rng.mostly_small(0, 255),
                );
            }
            36 => {
                // A focus rectangle is of dashes of one unit.
                let (matrix, rect) = dashed_rect_scene(rng);
                draw_focus_rect(device, &matrix, &rect);
            }
            37 => {
                let alpha = if rng.flag() {
                    rng.float()
                } else {
                    rng.range(0, 64) as f32 / 64.0
                };
                let _ = device.multiply_alpha(alpha);
            }
            38 => {
                let mask = match rng.below(3) {
                    0 => Some(random_bitmap(rng)),
                    _ => DIBitmap::with_size(
                        device.get_width(),
                        device.get_height(),
                        DibFormat::Mask8bpp,
                    ),
                };
                if let Some(mask) = mask {
                    let _ = device.multiply_alpha_mask(&mask);
                }
            }
            39 => device.clear(rng.color()),
            40 => device.set_group_knockout(rng.flag()),
            41 => {
                // Saved and restored by a guard, with whatever happens in
                // between.
                let mut restorer = StateRestorer::new(device);
                let _ = restorer.set_clip_rect(&rng.rect());
                let _ = restorer.fill_rect(&rng.rect(), rng.color());
                if rng.one_in(3) {
                    restorer.restore_state(rng.flag());
                }
            }
            42 => {
                let _ = device.get_device_driver().get_clip_box();
                device.get_device_driver_mut().restore_state(rng.flag());
            }
            _ => {
                let _ = (
                    device.can_use_argb_premul(),
                    device.get_width(),
                    device.get_height(),
                    device.get_device_type(),
                    device.render_cap_get_bits(),
                    device.render_cap_blend_mode(),
                    device.render_cap_soft_clip(),
                    device.render_cap_alpha_output(),
                    device.get_bitmap().is_some(),
                    device.get_back_drop().is_some(),
                    *device.get_clip_box(),
                    RenderDevice::get_flip_matrix(
                        rng.float(),
                        rng.float(),
                        rng.float(),
                        rng.float(),
                    ),
                );
            }
        }
    }
    for continuation in &mut continuations {
        let mut guard = 0;
        while device.continue_dibits(continuation.as_mut(), None) && guard < 2000 {
            guard += 1;
        }
    }
}

#[test]
fn render_device_on_a_bitmap_never_panics() {
    let mut rng = Rng::new(17);
    for _ in 0..rounds(6000) {
        // Any bitmap: the device is not made for one that cannot be drawn
        // on.
        let bitmap = if rng.one_in(6) {
            Rc::new(RefCell::new(random_bitmap(&mut rng)))
        } else {
            device_bitmap(&mut rng)
        };
        let backdrop = backdrop_for(&mut rng, &bitmap);
        let Some(mut device) =
            RenderDevice::create_for_bitmap(Rc::clone(&bitmap), backdrop.clone(), rng.one_in(3))
        else {
            continue;
        };
        exercise_device(&mut rng, &mut device, Some(&bitmap), backdrop.as_ref(), 14);
    }
}

#[test]
fn render_device_on_a_display_list_never_panics() {
    let mut rng = Rng::new(18);
    assert!(RenderDevice::create_with_driver(None).is_none());
    for _ in 0..rounds(6000) {
        let (width, height) = rng.device_size();
        let driver = DisplayListDeviceDriver::new(width, height);
        let list = driver.shared_display_list();
        let Some(mut device) = RenderDevice::create_with_driver(Some(Box::new(driver))) else {
            continue;
        };
        exercise_device(&mut rng, &mut device, None, None, 12);
        let _ = list.display_list().len();
    }
}

// ---------------------------------------------------------------------------
// The parts of the AGG device, by themselves.

#[test]
fn agg_bitmap_composer_never_panics() {
    let mut rng = Rng::new(19);
    for _ in 0..rounds(12000) {
        let dest: BitmapRef = Rc::new(RefCell::new(random_bitmap(&mut rng)));
        let mut clip = AggClipRgn::new(rng.range(0, 30), rng.range(0, 30));
        if rng.flag() {
            let (w, h) = (rng.range(1, 30), rng.range(1, 30));
            let mask = random_bitmap_of(&mut rng, DibFormat::Mask8bpp, w, h);
            clip.intersect_mask(rng.range(-5, 20), rng.range(-5, 20), Rc::new(mask));
        }
        let mut composer = AggBitmapComposer::new();
        if rng.one_in(10) {
            // Lines before it is told where they go.
            let line = rng.bytes_below(100);
            composer.compose_scanline(rng.int(), &line);
        }
        let dest_rect = if rng.one_in(4) {
            rng.rect()
        } else {
            rng.small_rect()
        };
        composer.compose(
            &dest,
            rng.flag().then_some(&clip),
            if rng.one_in(3) {
                rng.float()
            } else {
                rng.range(0, 64) as f32 / 64.0
            },
            rng.color(),
            &dest_rect,
            rng.flag(),
            rng.flag(),
            rng.flag(),
            rng.one_in(3),
            rng.blend_mode(),
        );
        for _ in 0..3 {
            let palette_len = match rng.below(4) {
                0 => 0,
                1 => rng.below(300) as usize,
                _ => 256,
            };
            let (width, height) = if rng.one_in(6) {
                rng.size()
            } else {
                (dest_rect.width(), dest_rect.height())
            };
            let accepted =
                composer.set_info(width, height, rng.any_format(), rng.palette(palette_len));
            if !accepted && !rng.one_in(4) {
                continue;
            }
            for _ in 0..4 {
                let line = rng.bytes_below(200);
                composer.compose_scanline(rng.mostly_small(-2, 40), &line);
            }
        }
    }
}

#[test]
fn agg_image_renderer_never_panics() {
    let mut rng = Rng::new(20);
    for _ in 0..rounds(20000) {
        let device: BitmapRef = if rng.one_in(6) {
            Rc::new(RefCell::new(random_bitmap(&mut rng)))
        } else {
            device_bitmap(&mut rng)
        };
        let mut clip = AggClipRgn::new(rng.range(0, 40), rng.range(0, 40));
        if rng.one_in(3) {
            let (w, h) = (rng.range(1, 30), rng.range(1, 30));
            let mask = random_bitmap_of(&mut rng, DibFormat::Mask8bpp, w, h);
            clip.intersect_mask(rng.range(-5, 20), rng.range(-5, 20), Rc::new(mask));
        }
        let source = if rng.flag() {
            image_for(&mut rng, Some(&device), None)
        } else {
            mask_for(&mut rng, Some(&device))
        };
        let mut renderer = AggImageRenderer::new(
            &device,
            (!rng.one_in(4)).then_some(&clip),
            source,
            if rng.one_in(3) {
                rng.float()
            } else {
                rng.range(0, 64) as f32 / 64.0
            },
            rng.color(),
            &rng.image_matrix(),
            &rng.options(),
            rng.one_in(3),
        );
        let mut pause = Pause {
            every: rng.below(3),
            asked: 0,
        };
        let mut guard = 0;
        while renderer.continue_(Some(&mut pause)) && guard < 2000 {
            guard += 1;
        }
        let _ = renderer.continue_(None);
    }
}
