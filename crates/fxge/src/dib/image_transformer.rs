// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/dib/cfx_imagetransformer.cpp,
// cfx_imagetransformer.h

//! `CFX_ImageTransformer`: draws a bitmap, whose unit square a matrix maps
//! to the device, as a bitmap of device pixels.
//!
//! There are three ways, chosen from the matrix:
//!
//! - a matrix that turns by a quarter (`kRotate`): the bitmap is stretched
//!   and its axes are swapped;
//! - a matrix that only scales (`kNormal`): the bitmap is stretched;
//! - any other (`kOther`): the bitmap is stretched to the lengths of the two
//!   sides of the parallelogram, and every pixel of the result is
//!   interpolated between the four pixels of the stretched bitmap around the
//!   point it comes from. The result of this way is kBgra, or k8bppMask for
//!   a mask.
//!
//! # What differs from the original
//!
//! - The source is handed to the stretcher and is not kept a second time; a
//!   transformer that has nothing to do (an empty result, a dimension out of
//!   range) lets go of it at once.
//! - Where the original overflows an `int` (undefined behaviour) on the way
//!   to the rectangle it gives the stretcher, and the rectangle that comes
//!   out with wrapping arithmetic is not valid (`FX_RECT::Valid`), nothing
//!   is made. The stretcher DCHECKs a valid rectangle.
//! - Where the interpolation of the original would read outside the
//!   stretched bitmap (it cannot, as long as the stretcher made the bitmap
//!   it was asked for), a 0 is read.

use fxcrt::system::fxsys_roundf;
use fxcrt::{FloatRect, Matrix, Rect};

use super::bitmap_storer::BitmapStorer;
use super::dibbase::DIBBase;
use super::dibitmap::DIBitmap;
use super::fx_dib::{DibFormat, ResampleOptions, argb_encode, cmyk_encode, fxcmyk_todib};
use super::image_stretcher::ImageStretcher;
use crate::pause::PauseIndicator;

/// `kBase`
const BASE: i32 = 256;
/// `kFix16`
const FIX16: f32 = 0.05;
/// `kOpaqueAlpha`
const OPAQUE_ALPHA: u8 = 0xff;

/// `CFX_ImageTransformer::BilinearData`
#[derive(Clone, Copy, Debug, Default)]
struct BilinearData {
    res_x: i32,
    res_y: i32,
    src_col_l: i32,
    src_row_l: i32,
    src_col_r: i32,
    src_row_r: i32,
    row_offset_l: usize,
    row_offset_r: usize,
}

/// `BilinearInterpolate`: component `c_offset` of the pixel between the four
/// pixels of `data` in `buf`, whose pixels have `bytes_per_pixel` bytes.
#[inline]
fn bilinear_interpolate(
    buf: &[u8],
    data: &BilinearData,
    bytes_per_pixel: usize,
    c_offset: usize,
) -> u8 {
    let i_resx = 255 - data.res_x;
    let col_bpp_l = data.src_col_l as usize * bytes_per_pixel;
    let col_bpp_r = data.src_col_r as usize * bytes_per_pixel;
    let at = |offset: usize| -> i32 { i32::from(buf.get(offset).copied().unwrap_or(0)) };
    let buf_u = data.row_offset_l + c_offset;
    let buf_d = data.row_offset_r + c_offset;
    let src_pos0 = at(buf_u + col_bpp_l);
    let src_pos1 = at(buf_u + col_bpp_r);
    let src_pos2 = at(buf_d + col_bpp_l);
    let src_pos3 = at(buf_d + col_bpp_r);
    // The two intermediate values are `uint8_t`s in the original.
    let r_pos_0 = i32::from(((src_pos0 * i_resx + src_pos1 * data.res_x) >> 8) as u8);
    let r_pos_1 = i32::from(((src_pos2 * i_resx + src_pos3 * data.res_x) >> 8) as u8);
    ((r_pos_0 * (255 - data.res_y) + r_pos_1 * data.res_y) >> 8) as u8
}

/// `CFX_BilinearMatrix`: a matrix in 24.8 fixed point.
struct BilinearMatrix {
    a: i32,
    b: i32,
    c: i32,
    d: i32,
    e: i32,
    f: i32,
}

impl BilinearMatrix {
    /// `CFX_BilinearMatrix::CFX_BilinearMatrix`
    fn new(src: &Matrix) -> Self {
        let base = BASE as f32;
        Self {
            a: fxsys_roundf(src.a * base),
            b: fxsys_roundf(src.b * base),
            c: fxsys_roundf(src.c * base),
            d: fxsys_roundf(src.d * base),
            e: fxsys_roundf(src.e * base),
            f: fxsys_roundf(src.f * base),
        }
    }

    /// `Transform`: returns (x1, y1, res_x, res_y), the pixel the point (x,
    /// y) comes from and how far into it, in 256ths.
    #[inline]
    fn transform(&self, x: i32, y: i32) -> (i32, i32, i32, i32) {
        // `TransformInternal`: the sums are of floats, in this order.
        let px = x as f32;
        let py = y as f32;
        let half = (BASE / 2) as f32;
        let val_x = self.a as f32 * px + self.c as f32 * py + self.e as f32 + half;
        let val_y = self.b as f32 * px + self.d as f32 * py + self.f as f32 + half;
        // pdfium::saturated_cast<int>: `as` saturates, and NaN is 0.
        let fixed_x = val_x as i32;
        let fixed_y = val_y as i32;
        let x1 = fixed_x / BASE;
        let y1 = fixed_y / BASE;
        let mut res_x = fixed_x % BASE;
        let mut res_y = fixed_y % BASE;
        if res_x < 0 && res_x > -BASE {
            res_x += BASE;
        }
        if res_y < 0 && res_y > -BASE {
            res_y += BASE;
        }
        (x1, y1, res_x, res_y)
    }
}

/// `InStretchBounds`
#[inline]
fn in_stretch_bounds(clip_rect: &Rect, col: i32, row: i32) -> bool {
    col >= 0 && col <= clip_rect.width() && row >= 0 && row <= clip_rect.height()
}

/// `AdjustCoords`
#[inline]
fn adjust_coords(clip_rect: &Rect, col: &mut i32, row: &mut i32) {
    if *col == clip_rect.width() {
        *col -= 1;
    }
    if *row == clip_rect.height() {
        *row -= 1;
    }
}

/// `CFX_ImageTransformer::CalcData`, without the destination bitmap.
struct CalcData<'a> {
    /// `matrix`: from the pixels of the result to those of the stretched
    /// bitmap.
    matrix: Matrix,
    /// `buf`: the pixels of the stretched bitmap.
    buf: &'a [u8],
    /// `pitch` of the stretched bitmap.
    pitch: u32,
}

/// `DoBilinearLoop`: calls `func` for every pixel of `bitmap`, which is the
/// result, that comes from inside `clip_rect`, with where it comes from and
/// with the bytes of the row from the pixel on. `increment` is the number of
/// bytes in a pixel of the result.
fn do_bilinear_loop<F>(
    bitmap: &mut DIBitmap,
    calc_data: &CalcData<'_>,
    result_rect: &Rect,
    clip_rect: &Rect,
    increment: usize,
    func: F,
) where
    F: Fn(&BilinearData, &mut [u8]),
{
    let matrix_fix = BilinearMatrix::new(&calc_data.matrix);
    let pitch = calc_data.pitch as usize;
    for row in 0..result_rect.height() {
        let dest_row = bitmap.writable_scanline(row);
        for col in 0..result_rect.width() {
            let mut d = BilinearData::default();
            (d.src_col_l, d.src_row_l, d.res_x, d.res_y) = matrix_fix.transform(col, row);
            if in_stretch_bounds(clip_rect, d.src_col_l, d.src_row_l) {
                adjust_coords(clip_rect, &mut d.src_col_l, &mut d.src_row_l);
                d.src_col_r = d.src_col_l + 1;
                d.src_row_r = d.src_row_l + 1;
                adjust_coords(clip_rect, &mut d.src_col_r, &mut d.src_row_r);
                // A row or column of -1 comes from a stretched bitmap
                // without pixels, of which there is none.
                if d.src_col_l < 0 || d.src_row_l < 0 || d.src_col_r < 0 || d.src_row_r < 0 {
                    continue;
                }
                d.row_offset_l = d.src_row_l as usize * pitch;
                d.row_offset_r = d.src_row_r as usize * pitch;
                if let Some(dest) = dest_row.get_mut(col as usize * increment..) {
                    func(&d, dest);
                }
            }
        }
    }
}

/// `*reinterpret_cast<uint32_t*>(dest) = value`
#[inline]
fn write_u32(dest: &mut [u8], value: u32) {
    for (d, s) in dest.iter_mut().zip(value.to_le_bytes()) {
        *d = s;
    }
}

/// `CFX_ImageTransformer::StretchType`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StretchType {
    /// `kNone`
    None,
    /// `kNormal`
    Normal,
    /// `kRotate`
    Rotate,
    /// `kOther`
    Other,
}

/// `CStretchEngine::IsValidDestinationDimension`, for a `float`. NaN is not
/// valid.
#[inline]
fn is_valid_destination_dimension(value: f32) -> bool {
    const MAX_IMAGE_DIMENSION: f32 = (1024 * 1024) as f32;
    (-MAX_IMAGE_DIMENSION..=MAX_IMAGE_DIMENSION).contains(&value)
}

/// `CFX_ImageTransformer`
pub struct ImageTransformer<S: DIBBase> {
    /// `matrix_`
    matrix: Matrix,
    /// `stretch_clip_`
    stretch_clip: Rect,
    /// `result_`
    result: Rect,
    /// `dest_to_stretch_`
    dest_to_stretch: Matrix,
    /// `stretcher_`, which holds `src_`.
    stretcher: Option<ImageStretcher<S>>,
    /// `storer_`
    storer: BitmapStorer,
    /// `type_`
    type_: StretchType,
}

impl<S: DIBBase> ImageTransformer<S> {
    /// `CFX_ImageTransformer::CFX_ImageTransformer`: a transformer of
    /// `source`, whose unit square `matrix` maps to the device, of which the
    /// device pixels in `clip` are made. The stretching of a source of less
    /// than a million pixels is done here.
    pub fn new(source: S, matrix: &Matrix, options: ResampleOptions, clip: Option<&Rect>) -> Self {
        let mut this = Self {
            matrix: *matrix,
            stretch_clip: Rect::default(),
            result: Rect::default(),
            dest_to_stretch: Matrix::IDENTITY,
            stretcher: None,
            storer: BitmapStorer::new(),
            type_: StretchType::None,
        };
        let matrix = this.matrix;

        let result_rect = matrix.get_unit_rect().get_closest_rect();
        let mut result_clip = result_rect;
        if let Some(clip) = clip {
            result_clip.intersect(clip);
        }

        if result_clip.is_empty() {
            return this;
        }

        this.result = result_clip;
        if matrix.a.abs() < matrix.b.abs() / 20.0
            && matrix.d.abs() < matrix.c.abs() / 20.0
            && matrix.a.abs() < 0.5
            && matrix.d.abs() < 0.5
        {
            let dest_width = result_rect.width();
            let dest_height = result_rect.height();
            result_clip.offset(
                result_rect.left.wrapping_neg(),
                result_rect.top.wrapping_neg(),
            );
            result_clip = result_clip.swapped_clip_box(
                dest_width,
                dest_height,
                matrix.c > 0.0,
                matrix.b < 0.0,
            );
            this.start_stretcher(
                StretchType::Rotate,
                source,
                dest_height,
                dest_width,
                result_clip,
                options,
            );
            return this;
        }
        if matrix.b.abs() < FIX16 && matrix.c.abs() < FIX16 {
            let dest_width_f = if matrix.a > 0.0 {
                matrix.a.ceil()
            } else {
                matrix.a.floor()
            };
            let dest_height_f = if matrix.d > 0.0 {
                -matrix.d.ceil()
            } else {
                -matrix.d.floor()
            };
            if !is_valid_destination_dimension(dest_width_f)
                || !is_valid_destination_dimension(dest_height_f)
            {
                return this;
            }
            let dest_width = dest_width_f as i32;
            let dest_height = dest_height_f as i32;
            result_clip.offset(
                result_rect.left.wrapping_neg(),
                result_rect.top.wrapping_neg(),
            );
            this.start_stretcher(
                StretchType::Normal,
                source,
                dest_width,
                dest_height,
                result_clip,
                options,
            );
            return this;
        }

        let stretch_width_f = matrix.a.hypot(matrix.b).ceil();
        if !is_valid_destination_dimension(stretch_width_f) {
            return this;
        }
        let stretch_width = stretch_width_f as i32;
        if stretch_width == 0 {
            return this;
        }

        let stretch_height_f = matrix.c.hypot(matrix.d).ceil();
        if !is_valid_destination_dimension(stretch_height_f) {
            return this;
        }
        let stretch_height = stretch_height_f as i32;
        if stretch_height == 0 {
            return this;
        }

        let mut stretch_to_dest = Matrix::new(1.0, 0.0, 0.0, -1.0, 0.0, stretch_height as f32);
        stretch_to_dest.concat(&Matrix::new(
            matrix.a / stretch_width as f32,
            matrix.b / stretch_width as f32,
            matrix.c / stretch_height as f32,
            matrix.d / stretch_height as f32,
            matrix.e,
            matrix.f,
        ));
        let dest_to_stretch = stretch_to_dest.get_inverse();

        let mut stretch_clip = dest_to_stretch
            .transform_rect(&FloatRect::from_rect(&result_clip))
            .get_outer_rect();
        if !stretch_clip.valid() {
            return this;
        }

        stretch_clip.intersect_ltrb(0, 0, stretch_width, stretch_height);
        if !stretch_clip.valid() {
            return this;
        }

        this.dest_to_stretch = dest_to_stretch;
        this.stretch_clip = stretch_clip;
        this.start_stretcher(
            StretchType::Other,
            source,
            stretch_width,
            stretch_height,
            stretch_clip,
            options,
        );
        this
    }

    /// `stretcher_ = std::make_unique<CFX_ImageStretcher>(&storer_, ...)`,
    /// `stretcher_->Start()` and `type_ = type`.
    fn start_stretcher(
        &mut self,
        type_: StretchType,
        source: S,
        dest_width: i32,
        dest_height: i32,
        clip_rect: Rect,
        options: ResampleOptions,
    ) {
        // The stretcher DCHECKs that the rectangle is valid. It is not only
        // where the original has overflowed an `int` on the way (a result
        // that begins at INT_MIN, whose left cannot be negated); nothing is
        // made of that.
        if !clip_rect.valid() {
            return;
        }
        let mut stretcher =
            ImageStretcher::new(source, dest_width, dest_height, clip_rect, options);
        stretcher.start(&mut self.storer);
        self.stretcher = Some(stretcher);
        self.type_ = type_;
    }

    /// `Continue`: returns true if `pause` stopped the work, and false once
    /// the bitmap is made.
    pub fn continue_(&mut self, pause: Option<&mut dyn PauseIndicator>) -> bool {
        if self.type_ == StretchType::None {
            return false;
        }

        let Some(stretcher) = self.stretcher.as_mut() else {
            return false;
        };
        if stretcher.continue_(&mut self.storer, pause) {
            return true;
        }

        match self.type_ {
            // Already handled separately at the beginning of this method.
            StretchType::None | StretchType::Normal => {}
            StretchType::Rotate => self.continue_rotate(),
            StretchType::Other => self.continue_other(),
        }
        false
    }

    /// `result`: where the bitmap is on the device.
    pub fn result(&self) -> &Rect {
        &self.result
    }

    /// `DetachBitmap`
    pub fn detach_bitmap(&mut self) -> Option<DIBitmap> {
        self.storer.detach()
    }

    /// `ContinueRotate`
    fn continue_rotate(&mut self) {
        if let Some(bitmap) = self.storer.bitmap() {
            let swapped = bitmap.swap_xy(self.matrix.c > 0.0, self.matrix.b < 0.0);
            self.storer.replace(swapped);
        }
    }

    /// `ContinueOther`
    fn continue_other(&mut self) {
        let Some(stretched) = self.storer.bitmap() else {
            return;
        };
        let Some(stretcher) = self.stretcher.as_ref() else {
            return;
        };

        let dest_format = if stretcher.source().is_mask_format() {
            DibFormat::Mask8bpp
        } else {
            DibFormat::Bgra
        };
        let mut transformed = DIBitmap::new();
        if !transformed.create(self.result.width(), self.result.height(), dest_format) {
            return;
        }

        let mut result2stretch = Matrix::new(
            1.0,
            0.0,
            0.0,
            1.0,
            self.result.left as f32,
            self.result.top as f32,
        );
        result2stretch.concat(&self.dest_to_stretch);
        result2stretch.translate(
            self.stretch_clip.left.wrapping_neg() as f32,
            self.stretch_clip.top.wrapping_neg() as f32,
        );

        let calc_data = CalcData {
            matrix: result2stretch,
            buf: stretched.buffer(),
            pitch: stretched.pitch(),
        };

        if stretched.is_mask_format() {
            self.calc_alpha(&mut transformed, &calc_data);
        } else {
            let src_bytes_per_pixel = (stretched.bpp() / 8) as usize;
            if src_bytes_per_pixel == 1 {
                self.calc_mono(&mut transformed, &calc_data, stretched);
            } else {
                self.calc_color(
                    &mut transformed,
                    &calc_data,
                    dest_format,
                    src_bytes_per_pixel,
                    stretched.is_alpha_format(),
                );
            }
        }
        self.storer.replace(Some(transformed));
    }

    /// `CalcAlpha`
    fn calc_alpha(&self, bitmap: &mut DIBitmap, calc_data: &CalcData<'_>) {
        let buf = calc_data.buf;
        do_bilinear_loop(
            bitmap,
            calc_data,
            &self.result,
            &self.stretch_clip,
            1,
            |data, dest| {
                dest[0] = bilinear_interpolate(buf, data, 1, 0);
            },
        );
    }

    /// `CalcMono`
    fn calc_mono(&self, bitmap: &mut DIBitmap, calc_data: &CalcData<'_>, stretched: &DIBitmap) {
        let mut argb = [0u32; 256];
        if stretched.has_palette() {
            for (entry, color) in argb.iter_mut().zip(stretched.palette_slice()) {
                *entry = *color;
            }
        } else {
            for (i, entry) in argb.iter_mut().enumerate() {
                let i = i as u32;
                *entry = argb_encode(0xff, i, i, i);
            }
        }
        let dest_bytes_per_pixel = (bitmap.bpp() / 8) as usize;
        let buf = calc_data.buf;
        do_bilinear_loop(
            bitmap,
            calc_data,
            &self.result,
            &self.stretch_clip,
            dest_bytes_per_pixel,
            |data, dest| {
                let idx = bilinear_interpolate(buf, data, 1, 0);
                write_u32(dest, argb[usize::from(idx)]);
            },
        );
    }

    /// `CalcColor`
    fn calc_color(
        &self,
        bitmap: &mut DIBitmap,
        calc_data: &CalcData<'_>,
        dest_format: DibFormat,
        src_bytes_per_pixel: usize,
        src_is_alpha: bool,
    ) {
        debug_assert!(dest_format == DibFormat::Mask8bpp || dest_format == DibFormat::Bgra);
        let dest_bytes_per_pixel = (bitmap.bpp() / 8) as usize;
        let buf = calc_data.buf;
        if !src_is_alpha {
            do_bilinear_loop(
                bitmap,
                calc_data,
                &self.result,
                &self.stretch_clip,
                dest_bytes_per_pixel,
                |data, dest| {
                    let b = bilinear_interpolate(buf, data, src_bytes_per_pixel, 0);
                    let g = bilinear_interpolate(buf, data, src_bytes_per_pixel, 1);
                    let r = bilinear_interpolate(buf, data, src_bytes_per_pixel, 2);
                    write_u32(
                        dest,
                        argb_encode(
                            u32::from(OPAQUE_ALPHA),
                            u32::from(r),
                            u32::from(g),
                            u32::from(b),
                        ),
                    );
                },
            );
            return;
        }

        if dest_format == DibFormat::Bgra {
            do_bilinear_loop(
                bitmap,
                calc_data,
                &self.result,
                &self.stretch_clip,
                dest_bytes_per_pixel,
                |data, dest| {
                    let b = bilinear_interpolate(buf, data, src_bytes_per_pixel, 0);
                    let g = bilinear_interpolate(buf, data, src_bytes_per_pixel, 1);
                    let r = bilinear_interpolate(buf, data, src_bytes_per_pixel, 2);
                    let alpha = bilinear_interpolate(buf, data, src_bytes_per_pixel, 3);
                    write_u32(
                        dest,
                        argb_encode(u32::from(alpha), u32::from(r), u32::from(g), u32::from(b)),
                    );
                },
            );
            return;
        }

        // What is left of CMYK bitmaps in the original. It is not reached:
        // the result is a mask only for a mask, which `calc_alpha` makes.
        do_bilinear_loop(
            bitmap,
            calc_data,
            &self.result,
            &self.stretch_clip,
            dest_bytes_per_pixel,
            |data, dest| {
                let c = bilinear_interpolate(buf, data, src_bytes_per_pixel, 0);
                let m = bilinear_interpolate(buf, data, src_bytes_per_pixel, 1);
                let y = bilinear_interpolate(buf, data, src_bytes_per_pixel, 2);
                let k = bilinear_interpolate(buf, data, src_bytes_per_pixel, 3);
                write_u32(
                    dest,
                    fxcmyk_todib(cmyk_encode(
                        u32::from(c),
                        u32::from(m),
                        u32::from(y),
                        u32::from(k),
                    )),
                );
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilinear_matrix_transform() {
        let identity = BilinearMatrix::new(&Matrix::new(1.0, 0.0, 0.0, 1.0, 0.0, 0.0));
        // The middle of the pixel: half of kBase is added.
        assert_eq!((3, 2, 128, 128), identity.transform(3, 2));

        // A negative coordinate: the division truncates towards zero, and
        // the remainder is made positive.
        let shifted = BilinearMatrix::new(&Matrix::new(1.0, 0.0, 0.0, 1.0, -2.25, -0.75));
        assert_eq!((-1, 0, 64, -64 + 256), shifted.transform(0, 0));
        assert_eq!((0, 1, 64, 192), shifted.transform(2, 2));

        // Rounded to 256ths, half away from zero.
        let fine = BilinearMatrix::new(&Matrix::new(
            128.5 / 256.0,
            0.0,
            0.0,
            -127.5 / 256.0,
            0.0,
            0.0,
        ));
        assert_eq!(129, fine.a);
        assert_eq!(-128, fine.d);

        // What no int holds is the largest or the smallest int, and NaN 0.
        let huge = BilinearMatrix::new(&Matrix::new(1.0e9, f32::NAN, 0.0, -1.0e9, 0.0, 0.0));
        assert_eq!(i32::MAX, huge.a);
        assert_eq!(0, huge.b);
        assert_eq!(i32::MIN, huge.d);
        assert_eq!(
            (i32::MAX / 256, i32::MIN / 256, 255, -(i32::MIN % 256)),
            huge.transform(100, 100)
        );
    }

    #[test]
    fn bilinear_interpolate_rounds_down_twice() {
        let buf = [10, 20, 30, 40];
        let mut data = BilinearData {
            res_x: 128,
            res_y: 64,
            src_col_l: 0,
            src_row_l: 0,
            src_col_r: 1,
            src_row_r: 1,
            row_offset_l: 0,
            row_offset_r: 2,
        };
        // (10 * 127 + 20 * 128) >> 8 = 14, (30 * 127 + 40 * 128) >> 8 = 34,
        // (14 * 191 + 34 * 64) >> 8 = 18.
        assert_eq!(18, bilinear_interpolate(&buf, &data, 1, 0));
        // The weights are of 255, not of 256, so a pixel is never quite
        // kept: 10 * 255 >> 8 = 9, 9 * 255 >> 8 = 8.
        data.res_x = 0;
        data.res_y = 0;
        assert_eq!(8, bilinear_interpolate(&buf, &data, 1, 0));
        // Two bytes a pixel, the second component: 20 * 255 >> 8 = 19,
        // 19 * 255 >> 8 = 18.
        data.src_col_r = 0;
        assert_eq!(18, bilinear_interpolate(&buf, &data, 2, 1));
    }

    #[test]
    fn in_stretch_bounds_and_adjust_coords() {
        let clip = Rect::new(3, 4, 8, 6);
        assert!(in_stretch_bounds(&clip, 0, 0));
        assert!(in_stretch_bounds(&clip, 5, 2));
        assert!(!in_stretch_bounds(&clip, 6, 2));
        assert!(!in_stretch_bounds(&clip, 5, 3));
        assert!(!in_stretch_bounds(&clip, -1, 0));

        let (mut col, mut row) = (5, 2);
        adjust_coords(&clip, &mut col, &mut row);
        assert_eq!((4, 1), (col, row));
        adjust_coords(&clip, &mut col, &mut row);
        assert_eq!((4, 1), (col, row));
    }

    #[test]
    fn valid_destination_dimension() {
        assert!(is_valid_destination_dimension(0.0));
        assert!(is_valid_destination_dimension(1048576.0));
        assert!(is_valid_destination_dimension(-1048576.0));
        assert!(!is_valid_destination_dimension(1048577.0));
        assert!(!is_valid_destination_dimension(-1048577.0));
        assert!(!is_valid_destination_dimension(f32::INFINITY));
        assert!(!is_valid_destination_dimension(f32::NAN));
    }

    /// The original negates INT_MIN here, which is undefined; the port
    /// makes nothing.
    #[test]
    fn result_that_begins_at_int_min() {
        let mut bitmap = DIBitmap::new();
        assert!(bitmap.create(3, 2, DibFormat::Bgra));
        let matrix = Matrix::new(0.4, -13.5, -2147483600.0, 1.0e-30, -13.5, -0.0);
        let clip = Rect::new(-5, -5, 5, 5);
        let mut transformer =
            ImageTransformer::new(&bitmap, &matrix, ResampleOptions::new(), Some(&clip));
        assert!(!transformer.continue_(None));
        assert_eq!(Rect::new(-5, -5, 0, 0), *transformer.result());
        assert!(transformer.detach_bitmap().is_none());
    }
}
