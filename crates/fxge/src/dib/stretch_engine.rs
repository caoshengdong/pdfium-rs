// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/dib/cstretchengine.cpp, cstretchengine.h

//! `CStretchEngine`: resamples a bitmap to another size, first along every
//! source row that is needed (the horizontal pass, into an intermediate
//! buffer) and then down the columns of that buffer (the vertical pass),
//! which hands each finished scanline to a [`ScanlineComposer`].
//!
//! The weights are 16.16 fixed point numbers in `uint32_t`, and the sums of
//! the original wrap around in `uint32_t`; so do the sums here.
//!
//! # What differs from the original
//!
//! - The engine owns its source, and the composer the scanlines go to is
//!   not kept: it is passed to [`StretchEngine::continue_`] and
//!   [`StretchEngine::stretch_vert`].
//! - A [`PixelWeight`] is a view of one entry of the [`WeightTable`], not a
//!   variable sized struct in a byte buffer. The size of an entry is still
//!   counted in the bytes of the original, for the 512 MB limit on a table.
//! - The Highway kernels of `cstretchengine_hwy.cpp` (`StretchHorzRunSimd`,
//!   `StretchHorzRunAlphaSimd`) and what plans their work (`PlanHorzGroups`,
//!   `StretchHorzGroup`, `StretchHorzRun`) are left out. A group of four
//!   columns computes exactly what the four columns compute one by one, in
//!   the same order, so the per-column path is what is ported, as in a build
//!   of the original in which [`stretch_horz_simd_available`] is false.
//! - `extra_mask_pitch_`, which the original calculates and never reads, is
//!   not kept.
//! - Where the original stops in a `CHECK` (a tap outside its source row, a
//!   colour index outside the palette, a destination format the transform
//!   method cannot write), the port goes on with what there is: a missing
//!   source byte adds nothing, a missing palette entry is 0, and nothing is
//!   written in a format that does not fit.

use fxcrt::Rect;
use fxcrt::system::fxsys_round;

use super::dibbase::DIBBase;
use super::dibitmap::try_alloc;
use super::fx_dib::{DibFormat, ResampleOptions};
use super::scanline_composer::ScanlineComposer;
use crate::calculate_pitch::calculate_pitch32;
use crate::pause::PauseIndicator;

/// `CStretchEngine::kFixedPointBits`
pub const FIXED_POINT_BITS: u32 = 16;
/// `CStretchEngine::kFixedPointOne`
pub const FIXED_POINT_ONE: u32 = 1 << FIXED_POINT_BITS;

/// `CStretchEngine::FixedFromDouble`
#[inline]
pub fn fixed_from_double(d: f64) -> u32 {
    fxsys_round(d * f64::from(FIXED_POINT_ONE)) as u32
}

/// `CStretchEngine::PixelFromFixed`
#[inline]
pub const fn pixel_from_fixed(fixed: u32) -> u8 {
    (fixed >> FIXED_POINT_BITS) as u8
}

/// `CStretchEngine::UseInterpolateBilinear`: whether to set the interpolate
/// bilinear option to get a smoother result.
pub fn use_interpolate_bilinear(
    options: &ResampleOptions,
    dest_width: i32,
    dest_height: i32,
    src_width: i32,
    src_height: i32,
) -> bool {
    let abs_dest_width = dest_width.wrapping_abs();
    let abs_dest_height = dest_height.wrapping_abs();
    !options.interpolate_bilinear
        && !options.no_smoothing
        && abs_dest_width != 0
        && i64::from(abs_dest_height / 8)
            < (i64::from(src_width) * i64::from(src_height)).wrapping_div(i64::from(abs_dest_width))
}

/// `CStretchEngine::IsValidDestinationDimension`
#[inline]
pub fn is_valid_destination_dimension(value: i64) -> bool {
    const MAX_IMAGE_DIMENSION: i64 = 1024 * 1024;
    (-MAX_IMAGE_DIMENSION..=MAX_IMAGE_DIMENSION).contains(&value)
}

/// `StretchHorzSimdAvailable`: whether there are vector kernels for groups
/// of four columns. There are none in the port, as in a build of the
/// original whose only Highway target is the scalar one; every column takes
/// the per-column path.
#[inline]
pub const fn stretch_horz_simd_available() -> bool {
    false
}

/// `sizeof(CStretchEngine::PixelWeight)`: two `int` and one weight.
const PIXEL_WEIGHT_BYTES: usize = 12;

/// `TotalBytesForWeightCount`: `None` where the original dies of overflow.
fn total_bytes_for_weight_count(weight_count: usize) -> Option<usize> {
    // Always room for one weight even for empty ranges.
    let extra_weights = weight_count.saturating_sub(1);
    extra_weights
        .checked_mul(std::mem::size_of::<u32>())?
        .checked_add(PIXEL_WEIGHT_BYTES)
}

/// `CStretchEngine::PixelWeight`: the source positions a destination pixel
/// is made of, and the weight of each.
#[derive(Clone, Copy, Debug)]
pub struct PixelWeight<'a> {
    /// `src_start_`
    pub src_start: i32,
    /// `src_end_`. Note: inclusive, [0, -1] for an empty range at 0.
    pub src_end: i32,
    /// `weights_`, all that the entry has room for.
    weights: &'a [u32],
}

impl<'a> PixelWeight<'a> {
    /// `GetSrcStart`: the first source position this pixel taps.
    #[inline]
    pub fn get_src_start(&self) -> usize {
        self.src_start as usize
    }

    /// `GetWeights`: one weight per source position in
    /// [`src_start`, `src_end`]; empty for an empty range.
    #[inline]
    pub fn get_weights(&self) -> &'a [u32] {
        if self.src_end < self.src_start {
            return &[];
        }
        let count = (i64::from(self.src_end) - i64::from(self.src_start) + 1) as usize;
        self.weights.get(..count).unwrap_or(self.weights)
    }
}

/// `CStretchEngine::WeightTable`
#[derive(Clone, Debug, Default)]
pub struct WeightTable {
    dest_min: i32,
    /// `item_size_bytes_`: the size of an entry in the original.
    item_size_bytes: usize,
    /// `weight_tables_size_bytes_`
    weight_tables_size_bytes: usize,
    /// The number of weights an entry has room for.
    stride: usize,
    /// `src_start_` and `src_end_` of every entry.
    ranges: Vec<(i32, i32)>,
    /// `weights_` of every entry, `stride` each.
    weights: Vec<u32>,
}

impl WeightTable {
    /// `CStretchEngine::WeightTable::WeightTable`
    pub fn new() -> Self {
        Self::default()
    }

    /// `PixelWeight::SetStartEnd`. False where the original CHECKs.
    fn set_start_end(
        &mut self,
        item: usize,
        src_start: i32,
        src_end: i32,
        weight_count: usize,
    ) -> bool {
        if src_start < 0 {
            return false;
        }
        if i64::from(src_end) - i64::from(src_start) >= i64::from(weight_count as i32) {
            return false;
        }
        match self.ranges.get_mut(item) {
            Some(range) => {
                *range = (src_start, src_end);
                true
            }
            None => false,
        }
    }

    /// `PixelWeight::SetWeightForPosition`
    fn set_weight_for_position(&mut self, item: usize, position: i32, weight: u32) {
        let Some(&(src_start, src_end)) = self.ranges.get(item) else {
            return;
        };
        if position < src_start || position > src_end {
            return;
        }
        let at = item * self.stride + (position - src_start) as usize;
        if let Some(slot) = self.weights.get_mut(at) {
            *slot = weight;
        }
    }

    /// `PixelWeight::RemoveLastWeightAndAdjust`. The addition wraps around,
    /// which the original relies on to decrement the previous position.
    fn remove_last_weight_and_adjust(&mut self, item: usize, weight_change: u32) {
        let stride = self.stride;
        let Some(range) = self.ranges.get_mut(item) else {
            return;
        };
        if range.1 <= range.0 {
            return;
        }
        range.1 -= 1;
        let at = item * stride + (range.1 - range.0) as usize;
        if let Some(slot) = self.weights.get_mut(at) {
            *slot = slot.wrapping_add(weight_change);
        }
    }

    /// `CalculateWeights`: the weights of the destination pixels from
    /// `dest_min` to `dest_max`, of a destination of `dest_len` pixels made
    /// from a source of `src_len` pixels, of which those from `src_min` to
    /// `src_max` may be read. A negative `dest_len` produces the mirror
    /// image.
    #[allow(clippy::too_many_arguments)]
    pub fn calculate_weights(
        &mut self,
        dest_len: i32,
        dest_min: i32,
        dest_max: i32,
        src_len: i32,
        src_min: i32,
        src_max: i32,
        options: &ResampleOptions,
    ) -> bool {
        // 512MB should be large enough for this while preventing OOM.
        const MAX_TABLE_BYTES_ALLOWED: usize = 512 * 1024 * 1024;

        let bilinear = options.interpolate_bilinear;

        self.dest_min = 0;
        self.item_size_bytes = 0;
        self.weight_tables_size_bytes = 0;
        self.stride = 0;
        self.ranges.clear();
        self.weights.clear();
        if dest_len == 0 {
            return true;
        }

        if dest_min > dest_max {
            return false;
        }

        self.dest_min = dest_min;

        let scale = f64::from(src_len) / f64::from(dest_len);
        let base: f64 = if dest_len < 0 {
            f64::from(src_len)
        } else {
            0.0
        };
        let weight_count = (scale.abs().ceil() as usize).saturating_add(1);
        let Some(item_size_bytes) = total_bytes_for_weight_count(weight_count) else {
            return false;
        };
        self.item_size_bytes = item_size_bytes;

        let dest_range = (i64::from(dest_max) - i64::from(dest_min)) as usize;
        let max_table_items_allowed = MAX_TABLE_BYTES_ALLOWED / item_size_bytes;
        if dest_range > max_table_items_allowed {
            return false;
        }

        self.weight_tables_size_bytes = dest_range * item_size_bytes;
        self.stride = weight_count.max(1);
        self.ranges.resize(dest_range, (0, 0));
        self.weights.resize(dest_range * self.stride, 0);
        let src_max_minus_1 = src_max.wrapping_sub(1);
        if options.no_smoothing || scale.abs() < 1.0 {
            for dest_pixel in dest_min..dest_max {
                let item = (i64::from(dest_pixel) - i64::from(dest_min)) as usize;
                let src_pos = f64::from(dest_pixel) * scale + scale / 2.0 + base;
                if bilinear {
                    let mut src_start = (src_pos - 0.5).floor() as i32;
                    let mut src_end = (src_pos + 0.5).floor() as i32;
                    src_start = src_start.max(src_min);
                    src_end = src_end.min(src_max_minus_1);
                    if !self.set_start_end(item, src_start, src_end, weight_count) {
                        return false;
                    }
                    if src_start >= src_end {
                        // Always room for one weight per size calculation.
                        self.weights[item * self.stride] = FIXED_POINT_ONE;
                    } else {
                        let second_weight = fixed_from_double(src_pos - f64::from(src_start) - 0.5);
                        self.set_weight_for_position(
                            item,
                            src_start,
                            FIXED_POINT_ONE.wrapping_sub(second_weight),
                        );
                        self.set_weight_for_position(item, src_start + 1, second_weight);
                    }
                } else {
                    let pixel_pos = src_pos.floor() as i32;
                    let src_start = pixel_pos.max(src_min);
                    let src_end = pixel_pos.min(src_max_minus_1);
                    if !self.set_start_end(item, src_start, src_end, weight_count) {
                        return false;
                    }
                    self.weights[item * self.stride] = FIXED_POINT_ONE;
                }
            }
            return true;
        }

        for dest_pixel in dest_min..dest_max {
            let item = (i64::from(dest_pixel) - i64::from(dest_min)) as usize;
            let src_start = f64::from(dest_pixel) * scale + base;
            let src_end = src_start + scale;
            let mut start_i = src_start.min(src_end).floor() as i32;
            let mut end_i = src_start.max(src_end).floor() as i32;
            start_i = start_i.max(src_min);
            end_i = end_i.min(src_max_minus_1);
            if start_i > end_i {
                // `start_i` is already at least `src_min`, so the lower bound
                // only matters when the source range is empty: `src_max` is
                // then 0 and clamping from above alone would store a negative
                // position.
                start_i = start_i.clamp(0, src_max_minus_1.max(0));
                if !self.set_start_end(item, start_i, start_i, weight_count) {
                    return false;
                }
                continue;
            }
            if !self.set_start_end(item, start_i, end_i, weight_count) {
                return false;
            }
            let mut remaining = FIXED_POINT_ONE;
            let mut rounding_error = 0.0f64;
            for j in start_i..end_i {
                let mut dest_start = (f64::from(j) - base) / scale;
                let mut dest_end = (f64::from(j + 1) - base) / scale;
                if dest_start > dest_end {
                    std::mem::swap(&mut dest_start, &mut dest_end);
                }
                let area_start = dest_start.max(f64::from(dest_pixel));
                let area_end = dest_end.min(f64::from(dest_pixel) + 1.0);
                let weight = (area_end - area_start).max(0.0);
                let fixed_weight = fixed_from_double(weight + rounding_error);
                self.set_weight_for_position(item, j, fixed_weight);
                remaining = remaining.wrapping_sub(fixed_weight);
                rounding_error = weight - f64::from(fixed_weight) / f64::from(FIXED_POINT_ONE);
            }
            // Note: underflow is defined behaviour for unsigned types and
            // will result in an out-of-range value.
            if remaining != 0 && remaining <= FIXED_POINT_ONE {
                self.set_weight_for_position(item, end_i, remaining);
            } else {
                self.remove_last_weight_and_adjust(item, remaining);
            }
        }
        true
    }

    /// `GetPixelWeight`: `None` for a pixel that the table was not
    /// calculated for.
    #[inline]
    pub fn get_pixel_weight(&self, pixel: i32) -> Option<PixelWeight<'_>> {
        let item = usize::try_from(i64::from(pixel) - i64::from(self.dest_min)).ok()?;
        let &(src_start, src_end) = self.ranges.get(item)?;
        let at = item * self.stride;
        let weights = self.weights.get(at..at + self.stride)?;
        Some(PixelWeight {
            src_start,
            src_end,
            weights,
        })
    }
}

/// `CStretchEngine::State`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Initial,
    Horizontal,
    Vertical,
}

/// `CStretchEngine::TransformMethod`. ToManyBpp means To24OrTo32Bpp here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TransformMethod {
    /// `k1BppTo8Bpp`
    Bpp1To8Bpp,
    /// `k1BppToManyBpp`
    Bpp1ToManyBpp,
    /// `k8BppTo8Bpp`
    Bpp8To8Bpp,
    /// `k8BppToManyBpp`
    Bpp8ToManyBpp,
    /// `kManyBpptoManyBpp`
    ManyBppToManyBpp,
    /// `kManyBpptoManyBppWithAlpha`
    ManyBppToManyBppWithAlpha,
}

/// `kBitsToBytes` of `CStretchEngine::Expand1BppRow`: maps a byte of eight
/// 1bpp pixels, most significant bit first, to eight bytes that are 0 or 255.
const BITS_TO_BYTES: [[u8; 8]; 256] = {
    let mut table = [[0u8; 8]; 256];
    let mut value = 0;
    while value < 256 {
        let mut bit = 0;
        while bit < 8 {
            table[value][bit] = if (value >> (7 - bit)) & 1 != 0 {
                255
            } else {
                0
            };
            bit += 1;
        }
        value += 1;
    }
    table
};

/// `CStretchEngine::Expand1BppRow`: expands `src_row` to one byte per pixel,
/// 0 or 255, in `expanded`. A source byte that the row does not have is 0.
fn expand_1bpp_row(expanded: &mut [u8], src_row: &[u8]) {
    for (i, chunk) in expanded.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        let value = src_row.get(i).copied().unwrap_or(0);
        *chunk = BITS_TO_BYTES[usize::from(value)];
    }
}

/// A shorter borrow of the pause indicator, to pass it on and keep it.
fn reborrow<'a>(
    pause: &'a mut Option<&mut dyn PauseIndicator>,
) -> Option<&'a mut dyn PauseIndicator> {
    match pause {
        Some(p) => Some(&mut **p),
        None => None,
    }
}

/// `CStretchEngine`
pub struct StretchEngine<S: DIBBase> {
    dest_format: DibFormat,
    dest_bpp: i32,
    source: S,
    /// `src_palette_`: the palette the source had when the engine was made.
    src_palette: Vec<u32>,
    src_width: i32,
    src_height: i32,
    dest_width: i32,
    dest_height: i32,
    dest_clip: Rect,
    dest_scanline: Vec<u8>,
    inter_buf: Vec<u8>,
    expanded_row: Vec<u8>,
    src_clip: Rect,
    inter_pitch: usize,
    resample_options: ResampleOptions,
    trans_method: TransformMethod,
    state: State,
    cur_row: i32,
    weight_table: WeightTable,
}

impl<S: DIBBase> StretchEngine<S> {
    /// `CStretchEngine::CStretchEngine`: an engine that stretches `source`
    /// to `dest_width` by `dest_height` pixels of `dest_format` (a negative
    /// size mirrors) and makes the pixels in `clip_rect` of that.
    pub fn new(
        dest_format: DibFormat,
        dest_width: i32,
        dest_height: i32,
        clip_rect: &Rect,
        source: S,
        options: &ResampleOptions,
    ) -> Self {
        let dest_bpp = dest_format.bpp();
        let src_bpp = source.bpp();
        let has_alpha = source.is_alpha_format();
        let src_palette = source.palette().to_vec();
        let src_width = source.width();
        let src_height = source.height();
        let mut engine = Self {
            dest_format,
            dest_bpp,
            source,
            src_palette,
            src_width,
            src_height,
            dest_width,
            dest_height,
            dest_clip: *clip_rect,
            dest_scanline: Vec::new(),
            inter_buf: Vec::new(),
            expanded_row: Vec::new(),
            src_clip: Rect::default(),
            inter_pitch: 0,
            resample_options: ResampleOptions::new(),
            trans_method: TransformMethod::ManyBppToManyBpp,
            state: State::Initial,
            cur_row: 0,
            weight_table: WeightTable::new(),
        };
        // The original DCHECKs that a source with alpha is kBgra, and the
        // destination too. Where they are not, the passes below find pixels
        // that are not of four bytes and leave them alone.

        let Some(size) = calculate_pitch32(dest_bpp, clip_rect.width()) else {
            return engine;
        };

        if !is_valid_destination_dimension(i64::from(dest_width))
            || !is_valid_destination_dimension(i64::from(dest_height))
        {
            return engine;
        }

        // The original ends the process if there is no memory for the
        // scanline; here the engine is one that makes nothing.
        let Some(dest_scanline) = try_alloc(size as usize) else {
            return engine;
        };
        engine.dest_scanline = dest_scanline;
        if dest_format == DibFormat::Bgrx {
            engine.dest_scanline.fill(255);
        }
        // `CalculatePitch32OrDie` of the same numbers as above.
        engine.inter_pitch = size as usize;
        if options.no_smoothing {
            engine.resample_options.no_smoothing = true;
        } else if use_interpolate_bilinear(options, dest_width, dest_height, src_width, src_height)
        {
            engine.resample_options.interpolate_bilinear = true;
        } else {
            engine.resample_options = *options;
        }
        let scale_x = f64::from(src_width as f32 / dest_width as f32);
        let scale_y = f64::from(src_height as f32 / dest_height as f32);
        let base_x: f64 = if dest_width > 0 {
            0.0
        } else {
            f64::from(dest_width)
        };
        let base_y: f64 = if dest_height > 0 {
            0.0
        } else {
            f64::from(dest_height)
        };
        let mut src_left = scale_x * (f64::from(clip_rect.left) + base_x);
        let mut src_right = scale_x * (f64::from(clip_rect.right) + base_x);
        let mut src_top = scale_y * (f64::from(clip_rect.top) + base_y);
        let mut src_bottom = scale_y * (f64::from(clip_rect.bottom) + base_y);
        if src_left > src_right {
            std::mem::swap(&mut src_left, &mut src_right);
        }
        if src_top > src_bottom {
            std::mem::swap(&mut src_top, &mut src_bottom);
        }
        engine.src_clip.left = src_left.floor() as i32;
        engine.src_clip.right = src_right.ceil() as i32;
        engine.src_clip.top = src_top.floor() as i32;
        engine.src_clip.bottom = src_bottom.ceil() as i32;
        let src_rect = Rect::new(0, 0, src_width, src_height);
        engine.src_clip.intersect(&src_rect);

        engine.trans_method = match src_bpp {
            1 => {
                if dest_bpp == 8 {
                    TransformMethod::Bpp1To8Bpp
                } else {
                    TransformMethod::Bpp1ToManyBpp
                }
            }
            8 => {
                if dest_bpp == 8 {
                    TransformMethod::Bpp8To8Bpp
                } else {
                    TransformMethod::Bpp8ToManyBpp
                }
            }
            _ => {
                if has_alpha {
                    TransformMethod::ManyBppToManyBppWithAlpha
                } else {
                    TransformMethod::ManyBppToManyBpp
                }
            }
        };
        engine
    }

    /// The bitmap that is stretched.
    #[inline]
    pub fn source(&self) -> &S {
        &self.source
    }

    /// `GetResampleOptionsForTest`
    #[inline]
    pub fn get_resample_options_for_test(&self) -> &ResampleOptions {
        &self.resample_options
    }

    /// The weights of the horizontal pass, once it has been started.
    #[inline]
    pub fn weight_table(&self) -> &WeightTable {
        &self.weight_table
    }

    /// `Continue`: goes on with the horizontal pass and, when that is done,
    /// does the vertical one, which gives the scanlines to `dest`. Returns
    /// true if `pause` stopped the work, which is then to be continued.
    pub fn continue_(
        &mut self,
        dest: &mut dyn ScanlineComposer,
        mut pause: Option<&mut dyn PauseIndicator>,
    ) -> bool {
        while self.state == State::Horizontal {
            if self.continue_stretch_horz(reborrow(&mut pause)) {
                return true;
            }

            self.state = State::Vertical;
            self.stretch_vert(dest);
        }
        false
    }

    /// `StartStretchHorz`
    pub fn start_stretch_horz(&mut self) -> bool {
        if self.dest_width == 0 || self.inter_pitch == 0 || self.dest_scanline.is_empty() {
            return false;
        }

        let size = usize::try_from(self.src_clip.height())
            .ok()
            .and_then(|height| height.checked_mul(self.inter_pitch))
            .unwrap_or(0);
        if size == 0 {
            return false;
        }
        let Some(inter_buf) = try_alloc(size) else {
            return false;
        };
        self.inter_buf = inter_buf;
        if !self.weight_table.calculate_weights(
            self.dest_width,
            self.dest_clip.left,
            self.dest_clip.right,
            self.src_width,
            self.src_clip.left,
            self.src_clip.right,
            &self.resample_options,
        ) {
            return false;
        }
        if self.src_width > 0
            && matches!(
                self.trans_method,
                TransformMethod::Bpp1To8Bpp | TransformMethod::Bpp1ToManyBpp
            )
        {
            // Eight pixels per source byte, so round up to whole source
            // bytes.
            let expanded_size = (self.src_width as usize).div_ceil(8) * 8;
            let Some(expanded_row) = try_alloc(expanded_size) else {
                return false;
            };
            self.expanded_row = expanded_row;
        }
        self.cur_row = self.src_clip.top;
        self.state = State::Horizontal;
        true
    }

    /// `ContinueStretchHorz`: resamples the source rows that are left, each
    /// into its row of the intermediate buffer. Returns true if `pause`
    /// stopped it.
    pub fn continue_stretch_horz(&mut self, mut pause: Option<&mut dyn PauseIndicator>) -> bool {
        if self.dest_width == 0 {
            return false;
        }
        if self
            .source
            .skip_to_scanline(self.cur_row, reborrow(&mut pause))
        {
            return true;
        }

        let bytes_per_pixel = (self.dest_bpp / 8) as usize;
        const STRETCH_PAUSE_ROWS: i32 = 10;
        let mut rows_to_go = STRETCH_PAUSE_ROWS;
        let inter_pitch = self.inter_pitch;
        let cols = self.dest_clip.left..self.dest_clip.right;
        while self.cur_row < self.src_clip.bottom {
            if rows_to_go == 0 {
                if let Some(pause) = reborrow(&mut pause)
                    && pause.need_to_pause_now()
                {
                    return true;
                }

                rows_to_go = STRETCH_PAUSE_ROWS;
            }

            let src_scan = self.source.get_scanline(self.cur_row);
            // A row that the intermediate buffer does not have: the pass
            // was not started.
            let Some(dest_span) = usize::try_from(self.cur_row.wrapping_sub(self.src_clip.top))
                .ok()
                .and_then(|row| row.checked_mul(inter_pitch))
                .and_then(|row_start| Some(row_start..row_start.checked_add(inter_pitch)?))
                .and_then(|range| self.inter_buf.get_mut(range))
            else {
                return false;
            };
            let weight_table = &self.weight_table;
            match self.trans_method {
                TransformMethod::Bpp1To8Bpp | TransformMethod::Bpp8To8Bpp => {
                    let src_row: &[u8] = if self.trans_method == TransformMethod::Bpp1To8Bpp {
                        expand_1bpp_row(&mut self.expanded_row, &src_scan);
                        &self.expanded_row
                    } else {
                        &src_scan
                    };
                    for (dest, col) in dest_span.iter_mut().zip(cols.clone()) {
                        let Some(pixel_weight) = weight_table.get_pixel_weight(col) else {
                            continue;
                        };
                        let weights = pixel_weight.get_weights();
                        let src_window = src_row.get(pixel_weight.get_src_start()..).unwrap_or(&[]);
                        let mut dest_a = 0u32;
                        for (weight, src_byte) in weights.iter().zip(src_window) {
                            dest_a = dest_a.wrapping_add(weight.wrapping_mul(u32::from(*src_byte)));
                        }
                        *dest = pixel_from_fixed(dest_a);
                    }
                }
                TransformMethod::Bpp1ToManyBpp | TransformMethod::Bpp8ToManyBpp => {
                    let src_row: &[u8] = if self.trans_method == TransformMethod::Bpp1ToManyBpp {
                        expand_1bpp_row(&mut self.expanded_row, &src_scan);
                        &self.expanded_row
                    } else {
                        &src_scan
                    };
                    let src_palette = &self.src_palette;
                    let is_bgr = self.dest_format == DibFormat::Bgr;
                    // 3 bytes per destination pixel, written contiguously.
                    for (dest, col) in dest_span
                        .as_chunks_mut::<3>()
                        .0
                        .iter_mut()
                        .zip(cols.clone())
                    {
                        let Some(pixel_weight) = weight_table.get_pixel_weight(col) else {
                            continue;
                        };
                        let weights = pixel_weight.get_weights();
                        let src_window = src_row.get(pixel_weight.get_src_start()..).unwrap_or(&[]);
                        let mut dest_r = 0u32;
                        let mut dest_g = 0u32;
                        let mut dest_b = 0u32;
                        for (weight, src_byte) in weights.iter().zip(src_window) {
                            let argb = src_palette
                                .get(usize::from(*src_byte))
                                .copied()
                                .unwrap_or(0);
                            if is_bgr {
                                dest_r =
                                    dest_r.wrapping_add(weight.wrapping_mul((argb >> 16) & 0xff));
                                dest_g =
                                    dest_g.wrapping_add(weight.wrapping_mul((argb >> 8) & 0xff));
                                dest_b = dest_b.wrapping_add(weight.wrapping_mul(argb & 0xff));
                            } else {
                                dest_b =
                                    dest_b.wrapping_add(weight.wrapping_mul((argb >> 24) & 0xff));
                                dest_g =
                                    dest_g.wrapping_add(weight.wrapping_mul((argb >> 16) & 0xff));
                                dest_r =
                                    dest_r.wrapping_add(weight.wrapping_mul((argb >> 8) & 0xff));
                            }
                        }
                        dest[0] = pixel_from_fixed(dest_b);
                        dest[1] = pixel_from_fixed(dest_g);
                        dest[2] = pixel_from_fixed(dest_r);
                    }
                }
                TransformMethod::ManyBppToManyBpp => {
                    // `bytes_per_pixel` is the source pixel stride as well as
                    // the destination's: both are kBgr (3 bytes) or kBgrx (4
                    // bytes, whose 4th byte is ignored and left untouched).
                    if bytes_per_pixel == 3 || bytes_per_pixel == 4 {
                        for (dest, col) in dest_span
                            .chunks_exact_mut(bytes_per_pixel)
                            .zip(cols.clone())
                        {
                            let Some(pixel_weight) = weight_table.get_pixel_weight(col) else {
                                continue;
                            };
                            let weights = pixel_weight.get_weights();
                            let window = pixel_weight
                                .get_src_start()
                                .checked_mul(bytes_per_pixel)
                                .and_then(|at| src_scan.get(at..))
                                .unwrap_or(&[]);
                            let mut dest_r = 0u32;
                            let mut dest_g = 0u32;
                            let mut dest_b = 0u32;
                            for (weight, src) in
                                weights.iter().zip(window.chunks_exact(bytes_per_pixel))
                            {
                                dest_b =
                                    dest_b.wrapping_add(weight.wrapping_mul(u32::from(src[0])));
                                dest_g =
                                    dest_g.wrapping_add(weight.wrapping_mul(u32::from(src[1])));
                                dest_r =
                                    dest_r.wrapping_add(weight.wrapping_mul(u32::from(src[2])));
                            }
                            dest[0] = pixel_from_fixed(dest_b);
                            dest[1] = pixel_from_fixed(dest_g);
                            dest[2] = pixel_from_fixed(dest_r);
                        }
                    }
                }
                TransformMethod::ManyBppToManyBppWithAlpha => {
                    // `has_alpha_` implies both source and destination are
                    // kBgra, so the pixels are 4 bytes.
                    if bytes_per_pixel == 4 {
                        for (dest, col) in dest_span
                            .as_chunks_mut::<4>()
                            .0
                            .iter_mut()
                            .zip(cols.clone())
                        {
                            let Some(pixel_weight) = weight_table.get_pixel_weight(col) else {
                                continue;
                            };
                            let weights = pixel_weight.get_weights();
                            let window = pixel_weight
                                .get_src_start()
                                .checked_mul(4)
                                .and_then(|at| src_scan.get(at..))
                                .unwrap_or(&[]);
                            let mut dest_a = 0u32;
                            let mut dest_r = 0u32;
                            let mut dest_g = 0u32;
                            let mut dest_b = 0u32;
                            for (weight, src) in weights.iter().zip(window.as_chunks::<4>().0) {
                                let pixel_weight = weight.wrapping_mul(u32::from(src[3])) / 255;
                                dest_b = dest_b
                                    .wrapping_add(pixel_weight.wrapping_mul(u32::from(src[0])));
                                dest_g = dest_g
                                    .wrapping_add(pixel_weight.wrapping_mul(u32::from(src[1])));
                                dest_r = dest_r
                                    .wrapping_add(pixel_weight.wrapping_mul(u32::from(src[2])));
                                dest_a = dest_a.wrapping_add(pixel_weight);
                            }
                            dest[0] = pixel_from_fixed(dest_b);
                            dest[1] = pixel_from_fixed(dest_g);
                            dest[2] = pixel_from_fixed(dest_r);
                            dest[3] = pixel_from_fixed(dest_a.wrapping_mul(255));
                        }
                    }
                }
            }
            rows_to_go -= 1;
            self.cur_row += 1;
        }
        false
    }

    /// `StretchVert`: makes every scanline of the destination from the rows
    /// of the intermediate buffer and gives it to `dest`.
    pub fn stretch_vert(&mut self, dest: &mut dyn ScanlineComposer) {
        if self.dest_height == 0 {
            return;
        }

        let mut table = WeightTable::new();
        if !table.calculate_weights(
            self.dest_height,
            self.dest_clip.top,
            self.dest_clip.bottom,
            self.src_height,
            self.src_clip.top,
            self.src_clip.bottom,
            &self.resample_options,
        ) {
            return;
        }

        let dest_cols = self.dest_clip.right.wrapping_sub(self.dest_clip.left);
        if dest_cols <= 0 {
            return;
        }

        let dest_bytes_per_pixel = (self.dest_bpp / 8) as usize;
        let Some(row_bytes) = (dest_cols as usize).checked_mul(dest_bytes_per_pixel) else {
            return;
        };
        if row_bytes > self.dest_scanline.len() {
            return;
        }

        // Taps are the outer loop, so each one reads a contiguous row of the
        // intermediate buffer into a row-wide accumulator. Per byte the taps
        // are still summed in tap order.
        let mut accum = vec![0u32; row_bytes];
        let inter_pitch = self.inter_pitch;

        for row in self.dest_clip.top..self.dest_clip.bottom {
            let Some(pixel_weight) = table.get_pixel_weight(row) else {
                return;
            };
            let weights = pixel_weight.get_weights();
            if !weights.is_empty()
                && (pixel_weight.src_start < self.src_clip.top
                    || pixel_weight.src_end >= self.src_clip.bottom)
            {
                // CHECK_GE(src_start_, src_clip_.top) and
                // CHECK_LT(src_end_, src_clip_.bottom) in the original.
                return;
            }

            // No taps for this row, so the tap loop below writes nothing:
            // zero the accumulator so the conversion sees defined values.
            if weights.is_empty() {
                accum.fill(0);
            }
            for (i, &weight) in weights.iter().enumerate() {
                let Some(src_row) =
                    usize::try_from(pixel_weight.src_start.wrapping_sub(self.src_clip.top))
                        .ok()
                        .and_then(|row| row.checked_add(i)?.checked_mul(inter_pitch))
                        .and_then(|at| Some(at..at.checked_add(row_bytes)?))
                        .and_then(|range| self.inter_buf.get(range))
                else {
                    return;
                };
                // The first tap assigns rather than accumulates.
                if i == 0 {
                    for (acc, src_byte) in accum.iter_mut().zip(src_row) {
                        *acc = weight.wrapping_mul(u32::from(*src_byte));
                    }
                } else {
                    for (acc, src_byte) in accum.iter_mut().zip(src_row) {
                        *acc = acc.wrapping_add(weight.wrapping_mul(u32::from(*src_byte)));
                    }
                }
            }

            let dest_row = &mut self.dest_scanline[..row_bytes];
            match self.trans_method {
                TransformMethod::Bpp1To8Bpp
                | TransformMethod::Bpp1ToManyBpp
                | TransformMethod::Bpp8To8Bpp => {
                    // Only the first channel of each destination pixel
                    // carries data on these paths; any remaining bytes are
                    // left untouched.
                    match dest_bytes_per_pixel {
                        1 => {
                            for (dest, acc) in dest_row.iter_mut().zip(&accum) {
                                *dest = pixel_from_fixed(*acc);
                            }
                        }
                        3 | 4 => {
                            for (dest, acc) in dest_row
                                .chunks_exact_mut(dest_bytes_per_pixel)
                                .zip(accum.chunks_exact(dest_bytes_per_pixel))
                            {
                                dest[0] = pixel_from_fixed(acc[0]);
                            }
                        }
                        _ => {}
                    }
                }
                TransformMethod::Bpp8ToManyBpp | TransformMethod::ManyBppToManyBpp => {
                    // The destination is kBgr (3 bytes per pixel, fully
                    // written) or kBgrx (4 bytes per pixel, 4th byte left
                    // untouched).
                    match dest_bytes_per_pixel {
                        3 => {
                            for (dest, acc) in dest_row.iter_mut().zip(&accum) {
                                *dest = pixel_from_fixed(*acc);
                            }
                        }
                        4 => {
                            for (dest, acc) in dest_row
                                .as_chunks_mut::<4>()
                                .0
                                .iter_mut()
                                .zip(accum.as_chunks::<4>().0)
                            {
                                dest[0] = pixel_from_fixed(acc[0]);
                                dest[1] = pixel_from_fixed(acc[1]);
                                dest[2] = pixel_from_fixed(acc[2]);
                            }
                        }
                        _ => {}
                    }
                }
                TransformMethod::ManyBppToManyBppWithAlpha => {
                    if dest_bytes_per_pixel == 4 {
                        for (dest, acc) in dest_row
                            .as_chunks_mut::<4>()
                            .0
                            .iter_mut()
                            .zip(accum.as_chunks::<4>().0)
                        {
                            let acc_alpha = acc[3];
                            // The quotients are `uint32_t` that the original
                            // keeps in `int`: one that is too large is
                            // negative and is clamped to 0. Without alpha
                            // there is no quotient.
                            let unpremultiply = |channel: u32| {
                                channel
                                    .wrapping_mul(255)
                                    .checked_div(acc_alpha)
                                    .map(|quotient| (quotient as i32).clamp(0, 255) as u8)
                            };
                            if let (Some(b), Some(g), Some(r)) = (
                                unpremultiply(acc[0]),
                                unpremultiply(acc[1]),
                                unpremultiply(acc[2]),
                            ) {
                                dest[0] = b;
                                dest[1] = g;
                                dest[2] = r;
                            }
                            // A pixel without alpha keeps the colour that the
                            // scanline had from the row before, as in the
                            // original.
                            dest[3] = pixel_from_fixed(acc_alpha);
                        }
                    }
                }
            }
            dest.compose_scanline(row.wrapping_sub(self.dest_clip.top), &self.dest_scanline);
        }
    }
}

#[cfg(test)]
mod tests;
