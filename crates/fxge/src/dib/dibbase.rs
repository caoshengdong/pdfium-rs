// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/dib/cfx_dibbase.cpp, cfx_dibbase.h

//! `CFX_DIBBase`: what every device independent bitmap can do, whether its
//! pixels are in memory ([`DIBitmap`]) or are decoded a line at a time (the
//! image of a PDF page).
//!
//! # How the class became a trait
//!
//! [`DIBBase`] has the virtual functions of the class and its small getters.
//! The operations the class implements once for all its descendants
//! (`Realize`, `ClipTo`, `ConvertTo`, `StretchTo`, `TransformTo`, `SwapXY`,
//! `CloneAlphaMask`, `GetOverlapRect`) are methods of `dyn DIBBase`, and the
//! same methods are on [`DIBitmap`].
//!
//! `RetainPtr<const CFX_DIBBase>` is `&dyn DIBBase` where the callee only
//! looks at the bitmap during the call, and [`DibSource`]
//! (`Rc<dyn DIBBase>`) where it keeps it. A bitmap that is still being drawn
//! into is an `Rc<RefCell<DIBitmap>>` ([`BitmapRef`]); `RefCell<DIBitmap>` is
//! a `DIBBase` too, so that such a bitmap can be handed on as a source without
//! copying it.
//!
//! A scanline is returned as a [`DibSpan`], which is a slice that may hold a
//! borrow of a `RefCell`. As with the pointer the original returns, it must
//! be let go before the next scanline of the same bitmap is asked for.
//!
//! # Left out
//!
//! - `FlipImage`, which only the Windows and XFA builds have, `RealizeIfNeeded`
//!   and `RealizeSkImage` (Windows and Skia) and the premultiplied format of
//!   the Skia build.
//! - `PDF_USE_LIBYUV`: the rows of PDFium itself are ported. libyuv gives the
//!   same bytes in every place it is used in this file.

use std::cell::{Ref, RefCell};
use std::ops::Deref;
use std::rc::Rc;

use fxcrt::{Matrix, Rect};

use super::bitmap_storer::BitmapStorer;
use super::dibitmap::DIBitmap;
use super::fx_dib::{
    BgrStruct, DibFormat, ResampleOptions, argb_encode, fxargb_b, fxargb_g, fxargb_r, fxrgb2gray,
};
use super::image_stretcher::ImageStretcher;
use super::image_transformer::ImageTransformer;
use crate::calculate_pitch::calculate_pitch8;
use crate::pause::PauseIndicator;

/// A borrowed span of a bitmap: a plain slice, a slice out of a `RefCell`,
/// or data made for the occasion.
pub enum DibSpan<'a, T: ?Sized + ToOwned + 'a> {
    /// A slice of the bitmap itself.
    Plain(&'a T),
    /// A slice of a bitmap or a line buffer that is in a `RefCell`.
    Cell(Ref<'a, T>),
    /// Data that belongs to nobody else.
    Owned(T::Owned),
}

impl<'a, T: ?Sized + ToOwned> Deref for DibSpan<'a, T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        match self {
            DibSpan::Plain(s) => s,
            DibSpan::Cell(r) => r,
            DibSpan::Owned(o) => std::borrow::Borrow::borrow(o),
        }
    }
}

impl<'a, T: ?Sized + ToOwned> From<&'a T> for DibSpan<'a, T> {
    #[inline]
    fn from(value: &'a T) -> Self {
        DibSpan::Plain(value)
    }
}

/// A scanline, or the whole buffer, of a bitmap.
pub type Scanline<'a> = DibSpan<'a, [u8]>;
/// The palette of a bitmap.
pub type PaletteSpan<'a> = DibSpan<'a, [u32]>;

/// `RetainPtr<const CFX_DIBBase>`, where it is kept.
pub type DibSource = Rc<dyn DIBBase>;
/// `RetainPtr<CFX_DIBitmap>`: a bitmap that several owners draw into and read.
pub type BitmapRef = Rc<RefCell<DIBitmap>>;

/// `CFX_DIBBase::kPaletteSize`
pub const PALETTE_SIZE: u32 = 256;

/// `CFX_DIBBase::kPlatformRGBFormat`: what a device bitmap is made of when
/// its colour needs no alpha. PDFium has kBgrx on Apple platforms, to match
/// CoreGraphics, and kBgr elsewhere; the port has no platform devices and
/// takes the 24-bit one everywhere, so that the same bytes come out on every
/// platform.
pub const PLATFORM_RGB_FORMAT: DibFormat = DibFormat::Bgr;

/// `CFX_DIBBase`: the base of all device independent bitmaps.
pub trait DIBBase {
    /// `GetWidth`
    fn width(&self) -> i32;
    /// `GetHeight`
    fn height(&self) -> i32;
    /// `GetPitch`
    fn pitch(&self) -> u32;
    /// `GetFormat`
    fn format(&self) -> DibFormat;
    /// `GetPaletteSpan`: empty if there is no palette.
    fn palette(&self) -> PaletteSpan<'_>;

    /// `GetScanline`. The scanline includes unused space at the end, if
    /// any. It is empty for a line that does not exist.
    fn get_scanline(&self, line: i32) -> Scanline<'_>;

    /// `GetBuffer`: empty if there is no data, or if the bitmap is not
    /// backed by one buffer, in which case the caller uses `get_scanline`.
    fn get_buffer(&self) -> Scanline<'_> {
        DibSpan::Plain(&[])
    }

    /// `SkipToScanline`
    fn skip_to_scanline(&self, _line: i32, _pause: Option<&mut dyn PauseIndicator>) -> bool {
        false
    }

    /// `GetEstimatedImageMemoryBurden`
    fn estimated_image_memory_burden(&self) -> usize {
        self.required_palette_size() * std::mem::size_of::<u32>()
    }

    /// `GetBPP`: bits per pixel, not bytes.
    #[inline]
    fn bpp(&self) -> i32 {
        self.format().bpp()
    }

    /// `IsMaskFormat`
    #[inline]
    fn is_mask_format(&self) -> bool {
        self.format().is_mask()
    }

    /// `IsAlphaFormat`
    #[inline]
    fn is_alpha_format(&self) -> bool {
        self.format().is_alpha()
    }

    /// `IsOpaqueImage`
    #[inline]
    fn is_opaque_image(&self) -> bool {
        !self.is_mask_format() && !self.is_alpha_format()
    }

    /// `HasPalette`
    #[inline]
    fn has_palette(&self) -> bool {
        !self.palette().is_empty()
    }

    /// `GetRequiredPaletteSize`
    fn required_palette_size(&self) -> usize {
        if self.is_mask_format() {
            return 0;
        }
        match self.bpp() {
            1 => 2,
            8 => 256,
            _ => 0,
        }
    }

    /// `GetPaletteArgb`
    fn palette_argb(&self, index: i32) -> u32 {
        // DCHECK((GetBPP() == 1 || GetBPP() == 8) && !IsMaskFormat());
        let palette = self.palette();
        if !palette.is_empty() {
            return usize::try_from(index)
                .ok()
                .and_then(|i| palette.get(i).copied())
                .unwrap_or(0);
        }
        if self.bpp() == 1 {
            return if index != 0 { 0xffffffff } else { 0xff000000 };
        }
        let index = index as u32;
        argb_encode(0xff, index, index, index)
    }

    /// `IsPremultiplied`: never, without Skia.
    #[inline]
    fn is_premultiplied(&self) -> bool {
        false
    }
}

/// A shared bitmap as a source. While somebody writes the bitmap (holds
/// `borrow_mut` of it) it cannot be read: it is then a bitmap without
/// pixels, of no size and of no format. The original reads and writes the
/// same bytes through two pointers in that case; who draws a bitmap onto
/// itself here copies it first (as the AGG device does).
impl DIBBase for RefCell<DIBitmap> {
    fn width(&self) -> i32 {
        self.try_borrow().map_or(0, |b| b.width())
    }
    fn height(&self) -> i32 {
        self.try_borrow().map_or(0, |b| b.height())
    }
    fn pitch(&self) -> u32 {
        self.try_borrow().map_or(0, |b| b.pitch())
    }
    fn format(&self) -> DibFormat {
        self.try_borrow().map_or(DibFormat::Invalid, |b| b.format())
    }
    fn palette(&self) -> PaletteSpan<'_> {
        match self.try_borrow() {
            Ok(bitmap) => DibSpan::Cell(Ref::map(bitmap, |b| b.palette_slice())),
            Err(_) => DibSpan::Plain(&[]),
        }
    }
    fn get_scanline(&self, line: i32) -> Scanline<'_> {
        match self.try_borrow() {
            Ok(bitmap) => DibSpan::Cell(Ref::map(bitmap, |b| b.scanline(line))),
            Err(_) => DibSpan::Plain(&[]),
        }
    }
    fn get_buffer(&self) -> Scanline<'_> {
        match self.try_borrow() {
            Ok(bitmap) => DibSpan::Cell(Ref::map(bitmap, |b| b.buffer())),
            Err(_) => DibSpan::Plain(&[]),
        }
    }
    fn estimated_image_memory_burden(&self) -> usize {
        self.try_borrow()
            .map_or(0, |b| b.estimated_image_memory_burden())
    }
}

/// Bit `col` of a 1bpp scanline, the leftmost pixel in the high bit. A pixel
/// that is past the end of the scanline is not set.
#[inline]
pub(crate) fn get_bit(scan: &[u8], col: usize) -> bool {
    scan.get(col / 8)
        .is_some_and(|b| b & (1 << (7 - col % 8)) != 0)
}

/// `dest_buf.subspan(Fx2DSizeOrDie(row, dest_pitch))`, empty when the row is
/// past the end.
#[inline]
fn dest_row(dest_buf: &mut [u8], row: usize, dest_pitch: usize) -> &mut [u8] {
    row.checked_mul(dest_pitch)
        .and_then(|start| dest_buf.get_mut(start..))
        .unwrap_or(&mut [])
}

fn dims(width: i32, height: i32) -> (usize, usize) {
    (
        usize::try_from(width).unwrap_or(0),
        usize::try_from(height).unwrap_or(0),
    )
}

/// `ConvertBuffer_1bppMaskToGray`
fn convert_buffer_1bpp_mask_to_gray(
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) {
    const SET_GRAY: u8 = 0xff;
    const RESET_GRAY: u8 = 0x00;
    let (width, height) = dims(width, height);
    for row in 0..height {
        let dest_span = dest_row(dest_buf, row, dest_pitch);
        let src_span = src.get_scanline(row as i32);
        for (col, dest) in dest_span.iter_mut().take(width).enumerate() {
            *dest = if get_bit(&src_span, col) {
                SET_GRAY
            } else {
                RESET_GRAY
            };
        }
    }
}

/// `ConvertBuffer_8bppMaskToGray`
fn convert_buffer_8bpp_mask_to_gray(
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) {
    let (width, height) = dims(width, height);
    for row in 0..height {
        let dest_span = dest_row(dest_buf, row, dest_pitch);
        let src_span = src.get_scanline(row as i32);
        let n = width.min(dest_span.len()).min(src_span.len());
        dest_span[..n].copy_from_slice(&src_span[..n]);
    }
}

/// `ConvertBuffer_8bppPltToGray`
fn convert_buffer_8bpp_plt_to_gray(
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) {
    let mut gray = [0u8; 256];
    {
        let src_palette = src.palette();
        for (input, output) in src_palette.iter().zip(gray.iter_mut()) {
            *output = fxrgb2gray(
                i32::from(fxargb_r(*input)),
                i32::from(fxargb_g(*input)),
                i32::from(fxargb_b(*input)),
            ) as u8;
        }
    }
    let (width, height) = dims(width, height);
    for row in 0..height {
        let dest_scan = dest_row(dest_buf, row, dest_pitch);
        let src_scan = src.get_scanline(row as i32);
        for (input, output) in src_scan.iter().take(width).zip(dest_scan.iter_mut()) {
            *output = gray[usize::from(*input)];
        }
    }
}

/// `ConvertBuffer_RgbToGray`, for a source of `src_comps` bytes a pixel.
fn convert_buffer_rgb_to_gray(
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
    src_comps: usize,
) {
    let (width, height) = dims(width, height);
    for row in 0..height {
        let dest_scan = dest_row(dest_buf, row, dest_pitch);
        let src_scan = src.get_scanline(row as i32);
        for (src_pix, dest_pix) in src_scan
            .chunks_exact(src_comps)
            .take(width)
            .zip(dest_scan.iter_mut())
        {
            *dest_pix = fxrgb2gray(
                i32::from(src_pix[2]),
                i32::from(src_pix[1]),
                i32::from(src_pix[0]),
            ) as u8;
        }
    }
}

/// `ConvertBuffer_IndexCopy`
fn convert_buffer_index_copy(
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) {
    if src.bpp() == 1 {
        let (width, height) = dims(width, height);
        for row in 0..height {
            let dest_span = dest_row(dest_buf, row, dest_pitch);
            let src_scan = src.get_scanline(row as i32);
            // All destination pixels are white, and black where the source
            // bit is set.
            for (col, dest) in dest_span.iter_mut().take(width).enumerate() {
                *dest = if get_bit(&src_scan, col) { 0 } else { 255 };
            }
        }
    } else {
        convert_buffer_8bpp_mask_to_gray(dest_buf, dest_pitch, width, height, src);
    }
}

/// `ConvertBuffer_PltToPltRgb8`: returns a palette of a fixed size.
fn convert_buffer_plt_to_plt_rgb8(
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) -> Vec<u32> {
    convert_buffer_index_copy(dest_buf, dest_pitch, width, height, src);
    let plt_size = src.required_palette_size();
    let palette = src.palette();
    let mut result = palette
        .get(..plt_size)
        .map(<[u32]>::to_vec)
        .unwrap_or_else(|| palette.to_vec());
    result.resize(plt_size, 0);
    result
}

/// `ConvertBuffer_1bppMaskToRgb`
fn convert_buffer_1bpp_mask_to_rgb(
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) {
    const SET_GRAY: u8 = 0xff;
    const RESET_GRAY: u8 = 0x00;
    let (width, height) = dims(width, height);
    for row in 0..height {
        let dest_scan = dest_row(dest_buf, row, dest_pitch);
        let src_scan = src.get_scanline(row as i32);
        for (col, dest) in dest_scan
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .take(width)
            .enumerate()
        {
            let value = if get_bit(&src_scan, col) {
                SET_GRAY
            } else {
                RESET_GRAY
            };
            dest.fill(value);
        }
    }
}

/// `ConvertBuffer_8bppMaskToRgb24` and `ConvertBuffer_8bppMaskToRgb32`. The
/// 4th byte of a 32-bit pixel is not touched.
fn convert_buffer_8bpp_mask_to_rgb(
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
    dest_comps: usize,
) {
    let (width, height) = dims(width, height);
    for row in 0..height {
        let dest_scan = dest_row(dest_buf, row, dest_pitch);
        let src_scan = src.get_scanline(row as i32);
        for (src_pix, dest_pix) in src_scan
            .iter()
            .take(width)
            .zip(dest_scan.chunks_exact_mut(dest_comps))
        {
            dest_pix[..3].fill(*src_pix);
        }
    }
}

/// `ConvertBuffer_1bppPltToRgb`
fn convert_buffer_1bpp_plt_to_rgb(
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) {
    let dst_palette: [[u8; 3]; 2] = {
        let src_palette = src.palette();
        let p0 = src_palette.first().copied().unwrap_or(0);
        let p1 = src_palette.get(1).copied().unwrap_or(0);
        [
            [fxargb_b(p0), fxargb_g(p0), fxargb_r(p0)],
            [fxargb_b(p1), fxargb_g(p1), fxargb_r(p1)],
        ]
    };
    let (width, height) = dims(width, height);
    for row in 0..height {
        let dest_scan = dest_row(dest_buf, row, dest_pitch);
        let src_scan = src.get_scanline(row as i32);
        for (col, dest) in dest_scan
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .take(width)
            .enumerate()
        {
            dest.copy_from_slice(&dst_palette[usize::from(get_bit(&src_scan, col))]);
        }
    }
}

/// `ConvertBuffer_8bppPltToRgb24` and `ConvertBuffer_8bppPltToRgb32`. The
/// 4th byte of a 32-bit pixel is not touched.
fn convert_buffer_8bpp_plt_to_rgb(
    dst_palette: &[BgrStruct<u8>; 256],
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
    dest_comps: usize,
) {
    let (width, height) = dims(width, height);
    for row in 0..height {
        let dest_scan = dest_row(dest_buf, row, dest_pitch);
        let src_scan = src.get_scanline(row as i32);
        for (src_index, dest_pix) in src_scan
            .iter()
            .take(width)
            .zip(dest_scan.chunks_exact_mut(dest_comps))
        {
            let pal_pix = &dst_palette[usize::from(*src_index)];
            dest_pix[0] = pal_pix.blue;
            dest_pix[1] = pal_pix.green;
            dest_pix[2] = pal_pix.red;
        }
    }
}

/// `ConvertBuffer_1bppToRgb`
fn convert_buffer_1bpp_to_rgb(
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) {
    if src.has_palette() {
        convert_buffer_1bpp_plt_to_rgb(dest_buf, dest_pitch, width, height, src);
    } else {
        convert_buffer_1bpp_mask_to_rgb(dest_buf, dest_pitch, width, height, src);
    }
}

/// `ConvertBuffer_8bppToRgb`
fn convert_buffer_8bpp_to_rgb(
    dest_format: DibFormat,
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) {
    let dest_comps = if dest_format.comps() == 3 { 3 } else { 4 };
    if src.has_palette() {
        let mut dst_palette = [BgrStruct::<u8>::default(); 256];
        {
            let src_palette = src.palette();
            for (src_color, dst_color) in src_palette.iter().zip(dst_palette.iter_mut()) {
                *dst_color = BgrStruct {
                    blue: fxargb_b(*src_color),
                    green: fxargb_g(*src_color),
                    red: fxargb_r(*src_color),
                };
            }
        }
        convert_buffer_8bpp_plt_to_rgb(
            &dst_palette,
            dest_buf,
            dest_pitch,
            width,
            height,
            src,
            dest_comps,
        );
    } else {
        convert_buffer_8bpp_mask_to_rgb(dest_buf, dest_pitch, width, height, src, dest_comps);
    }
}

/// `ConvertBuffer_24bppRgbToRgb24`
fn convert_buffer_24bpp_rgb_to_rgb24(
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) {
    let (width, height) = dims(width, height);
    let byte_count = width.saturating_mul(3);
    for row in 0..height {
        let dest_span = dest_row(dest_buf, row, dest_pitch);
        let src_span = src.get_scanline(row as i32);
        let n = byte_count.min(dest_span.len()).min(src_span.len());
        dest_span[..n].copy_from_slice(&src_span[..n]);
    }
}

/// `ConvertBuffer_32bppRgbToRgb24`
fn convert_buffer_32bpp_rgb_to_rgb24(
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) {
    let (width, height) = dims(width, height);
    for row in 0..height {
        let dest_span = dest_row(dest_buf, row, dest_pitch);
        let src_span = src.get_scanline(row as i32);
        for (src_pix, dest_pix) in src_span
            .as_chunks::<4>()
            .0
            .iter()
            .take(width)
            .zip(dest_span.as_chunks_mut::<3>().0)
        {
            dest_pix.copy_from_slice(&src_pix[..3]);
        }
    }
}

/// `ConvertBuffer_RgbToRgb32`, for a source of `src_comps` bytes a pixel.
/// The 4th byte of the destination pixel is not touched.
fn convert_buffer_rgb_to_rgb32(
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
    src_comps: usize,
) {
    let (width, height) = dims(width, height);
    for row in 0..height {
        let dest_scan = dest_row(dest_buf, row, dest_pitch);
        let src_scan = src.get_scanline(row as i32);
        for (src_pix, dest_pix) in src_scan
            .chunks_exact(src_comps)
            .take(width)
            .zip(dest_scan.as_chunks_mut::<4>().0)
        {
            dest_pix[..3].copy_from_slice(&src_pix[..3]);
        }
    }
}

/// `ConvertBuffer_8bppMask`
fn convert_buffer_8bpp_mask(
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) {
    match src.bpp() {
        1 => {
            // The original CHECKs that there is no palette.
            convert_buffer_1bpp_mask_to_gray(dest_buf, dest_pitch, width, height, src);
        }
        8 => {
            if src.has_palette() {
                convert_buffer_8bpp_plt_to_gray(dest_buf, dest_pitch, width, height, src);
            } else {
                convert_buffer_8bpp_mask_to_gray(dest_buf, dest_pitch, width, height, src);
            }
        }
        24 => convert_buffer_rgb_to_gray(dest_buf, dest_pitch, width, height, src, 3),
        32 => convert_buffer_rgb_to_gray(dest_buf, dest_pitch, width, height, src, 4),
        _ => {}
    }
}

/// `ConvertBuffer_Rgb`
fn convert_buffer_rgb(
    dest_format: DibFormat,
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) {
    match src.bpp() {
        1 => convert_buffer_1bpp_to_rgb(dest_buf, dest_pitch, width, height, src),
        8 => convert_buffer_8bpp_to_rgb(dest_format, dest_buf, dest_pitch, width, height, src),
        24 => convert_buffer_24bpp_rgb_to_rgb24(dest_buf, dest_pitch, width, height, src),
        32 => convert_buffer_32bpp_rgb_to_rgb24(dest_buf, dest_pitch, width, height, src),
        _ => {}
    }
}

/// `ConvertBuffer_Argb`. A 1bpp source is `NOTREACHED` in the original and
/// converts nothing here.
fn convert_buffer_argb(
    dest_format: DibFormat,
    dest_buf: &mut [u8],
    dest_pitch: usize,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) {
    match src.bpp() {
        8 => convert_buffer_8bpp_to_rgb(dest_format, dest_buf, dest_pitch, width, height, src),
        24 => convert_buffer_rgb_to_rgb32(dest_buf, dest_pitch, width, height, src, 3),
        32 => convert_buffer_rgb_to_rgb32(dest_buf, dest_pitch, width, height, src, 4),
        _ => {}
    }
}

/// `CFX_DIBBase::ConvertBuffer`: converts the pixels of `src` into
/// `dest_buf`, whose rows are `dest_pitch` bytes apart. Returns the colour
/// palette, or an empty vector if there is no palette.
///
/// The destination formats kInvalid, k1bppRgb and k1bppMask are `NOTREACHED`
/// in the original; nothing is converted for them.
pub fn convert_buffer(
    dest_format: DibFormat,
    dest_buf: &mut [u8],
    dest_pitch: u32,
    width: i32,
    height: i32,
    src: &dyn DIBBase,
) -> Vec<u32> {
    let dest_pitch = dest_pitch as usize;
    // Rows that the source does not have, and rows that do not begin in
    // `dest_buf`, are not converted: they are not walked either.
    let mut height = height.min(src.height());
    if dest_pitch != 0 {
        let dest_rows = dest_buf.len().div_ceil(dest_pitch);
        height = height.min(i32::try_from(dest_rows).unwrap_or(i32::MAX));
    }
    match dest_format {
        DibFormat::Invalid | DibFormat::Rgb1bpp | DibFormat::Mask1bpp => Vec::new(),
        DibFormat::Mask8bpp => {
            convert_buffer_8bpp_mask(dest_buf, dest_pitch, width, height, src);
            Vec::new()
        }
        DibFormat::Rgb8bpp => {
            let src_bpp = src.bpp();
            if src_bpp != 1 && src_bpp != 8 {
                // CHECK(src_bpp == 1 || src_bpp == 8) in the original.
                return Vec::new();
            }
            if src.has_palette() {
                return convert_buffer_plt_to_plt_rgb8(dest_buf, dest_pitch, width, height, src);
            }
            convert_buffer_8bpp_mask(dest_buf, dest_pitch, width, height, src);
            Vec::new()
        }
        DibFormat::Bgr => {
            convert_buffer_rgb(dest_format, dest_buf, dest_pitch, width, height, src);
            Vec::new()
        }
        DibFormat::Bgra | DibFormat::Bgrx => {
            convert_buffer_argb(dest_format, dest_buf, dest_pitch, width, height, src);
            Vec::new()
        }
    }
}

/// `CFX_DIBBase::ClipToInternal`
fn clip_to_internal(src: &dyn DIBBase, clip: Option<&Rect>) -> Option<DIBitmap> {
    let mut rect = Rect::new(0, 0, src.width(), src.height());
    if let Some(clip) = clip {
        rect.intersect(clip);
        if rect.is_empty() {
            return None;
        }
    }
    // Only a source that says that its width or its height is negative has
    // anything to the left of it or above it.
    if rect.left < 0 || rect.top < 0 {
        return None;
    }
    let mut new_bitmap = DIBitmap::new();
    if !new_bitmap.create(rect.width(), rect.height(), src.format()) {
        return None;
    }

    new_bitmap.set_palette(&src.palette());
    if src.bpp() == 1 && rect.left % 8 != 0 {
        // The original shifts whole 32-bit words that it reads and writes in
        // the byte order of the machine, which is little-endian wherever
        // PDFium runs; the same words are made here. (The original also
        // takes `GetWidth()` words of each scanline, which a scanline of
        // more than one pixel does not have, so that it stops in a CHECK.
        // Here the words that exist are shifted, and a missing one is 0.)
        let left_shift = (rect.left % 32) as u32;
        let right_shift = 32 - left_shift;
        let dword_count = (new_bitmap.pitch() / 4) as usize;
        let first = (rect.left / 32) as usize;
        for row in rect.top..rect.bottom {
            let src_scan = src.get_scanline(row);
            let word = |i: usize| -> u32 {
                let at = (first + i) * 4;
                let mut bytes = [0u8; 4];
                for (k, b) in bytes.iter_mut().enumerate() {
                    *b = src_scan.get(at + k).copied().unwrap_or(0);
                }
                u32::from_le_bytes(bytes)
            };
            let dst_scan = new_bitmap.writable_scanline(row - rect.top);
            for (i, dst) in dst_scan
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .take(dword_count)
                .enumerate()
            {
                let value = (word(i) << left_shift) | (word(i + 1) >> right_shift);
                dst.copy_from_slice(&value.to_le_bytes());
            }
        }
    } else {
        let copy_len = calculate_pitch8(new_bitmap.bpp() as u32, 1, new_bitmap.width())?;
        let copy_len = src.pitch().min(copy_len) as usize;

        // FX_SAFE_UINT32 offset = rect.left; offset *= GetBPP(); offset /= 8;
        let offset = (u32::try_from(rect.left)
            .ok()?
            .checked_mul(src.bpp() as u32)?
            / 8) as usize;

        for row in rect.top..rect.bottom {
            let src_scan = src.get_scanline(row);
            let src_scan = src_scan.get(offset..).unwrap_or(&[]);
            let dest_scan = new_bitmap.writable_scanline(row - rect.top);
            let n = copy_len.min(src_scan.len()).min(dest_scan.len());
            dest_scan[..n].copy_from_slice(&src_scan[..n]);
        }
    }
    Some(new_bitmap)
}

/// `CFX_DIBBase::GetOverlapRect`, for a destination of `self_width` by
/// `self_height` pixels.
#[allow(clippy::too_many_arguments)]
pub(crate) fn get_overlap_rect(
    self_width: i32,
    self_height: i32,
    dest_left: &mut i32,
    dest_top: &mut i32,
    width: &mut i32,
    height: &mut i32,
    src_width: i32,
    src_height: i32,
    src_left: &mut i32,
    src_top: &mut i32,
    clip_rect: Option<&Rect>,
) -> bool {
    if *width == 0 || *height == 0 {
        return false;
    }

    // DCHECK_GT(width, 0); DCHECK_GT(height, 0): built for release the
    // original goes on, and so does this.

    if *dest_left > self_width || *dest_top > self_height {
        return false;
    }

    let Some(safe_src_width) = src_left.checked_add(*width) else {
        return false;
    };
    let Some(safe_src_height) = src_top.checked_add(*height) else {
        return false;
    };

    let mut src_rect = Rect::new(*src_left, *src_top, safe_src_width, safe_src_height);
    let src_bound = Rect::new(0, 0, src_width, src_height);
    src_rect.intersect(&src_bound);

    let Some(x_offset) = dest_left.checked_sub(*src_left) else {
        return false;
    };
    let Some(y_offset) = dest_top.checked_sub(*src_top) else {
        return false;
    };
    let Some(safe_dest_left) = x_offset.checked_add(src_rect.left) else {
        return false;
    };
    let Some(safe_dest_top) = y_offset.checked_add(src_rect.top) else {
        return false;
    };
    let Some(safe_dest_right) = x_offset.checked_add(src_rect.right) else {
        return false;
    };
    let Some(safe_dest_bottom) = y_offset.checked_add(src_rect.bottom) else {
        return false;
    };

    let mut dest_rect = Rect::new(
        safe_dest_left,
        safe_dest_top,
        safe_dest_right,
        safe_dest_bottom,
    );
    let dest_bound = Rect::new(0, 0, self_width, self_height);
    dest_rect.intersect(&dest_bound);

    if let Some(clip_rect) = clip_rect {
        dest_rect.intersect(clip_rect);
    }
    *dest_left = dest_rect.left;
    *dest_top = dest_rect.top;

    let Some(new_src_left) = dest_left.checked_sub(x_offset) else {
        return false;
    };
    *src_left = new_src_left;

    let Some(new_src_top) = dest_top.checked_sub(y_offset) else {
        return false;
    };
    *src_top = new_src_top;

    if dest_rect.is_empty() {
        return false;
    }

    // What overlaps begins inside both bitmaps. It does not only where one
    // of them says that its width or its height is negative: nothing
    // overlaps that.
    if *dest_left < 0 || *dest_top < 0 || *src_left < 0 || *src_top < 0 {
        return false;
    }

    *width = dest_rect.width();
    *height = dest_rect.height();
    true
}

/// `CFX_DIBBase::CloneAlphaMask`
fn clone_alpha_mask(src: &dyn DIBBase) -> Option<DIBitmap> {
    // DCHECK_EQ(GetFormat(), FXDIB_Format::kBgra): of a source of another
    // format, every fourth byte is taken all the same.
    let mut mask = DIBitmap::new();
    if !mask.create(src.width(), src.height(), DibFormat::Mask8bpp) {
        return None;
    }
    let width = usize::try_from(src.width()).unwrap_or(0);
    for row in 0..src.height() {
        let src_scan = src.get_scanline(row);
        let dest_scan = mask.writable_scanline(row);
        for (src_pix, dest) in src_scan
            .as_chunks::<4>()
            .0
            .iter()
            .take(width)
            .zip(dest_scan.iter_mut())
        {
            *dest = src_pix[3];
        }
    }
    Some(mask)
}

/// `CFX_DIBBase::ConvertTo`. Only kBgr and k8bppRgb are supported, and
/// `dest_format` must differ from the format of the bitmap (both are CHECKs
/// in the original; here nothing is returned).
fn convert_to(src: &dyn DIBBase, dest_format: DibFormat) -> Option<DIBitmap> {
    if dest_format != DibFormat::Bgr && dest_format != DibFormat::Rgb8bpp {
        return None;
    }
    if dest_format == src.format() {
        return None;
    }

    let mut clone = DIBitmap::new();
    if !clone.create(src.width(), src.height(), dest_format) {
        return None;
    }

    let pitch = clone.pitch();
    let pal_8bpp = convert_buffer(
        dest_format,
        clone.writable_buffer(),
        pitch,
        src.width(),
        src.height(),
        src,
    );
    if !pal_8bpp.is_empty() {
        clone.take_palette(pal_8bpp);
    }
    Some(clone)
}

/// `CFX_DIBBase::SwapXY`
fn swap_xy(src: &dyn DIBBase, x_flip: bool, y_flip: bool) -> Option<DIBitmap> {
    let dest_clip = Rect::new(0, 0, src.height(), src.width());
    if dest_clip.is_empty() {
        return None;
    }

    let mut trans_bitmap = DIBitmap::new();
    let result_height = dest_clip.height();
    let result_width = dest_clip.width();
    if !trans_bitmap.create(result_width, result_height, src.format()) {
        return None;
    }

    trans_bitmap.set_palette(&src.palette());
    let dest_pitch = trans_bitmap.pitch() as usize;
    let result_rows = result_height as usize;
    let dest_span = trans_bitmap.writable_buffer();
    let dest_span = dest_span.get_mut(..dest_pitch * result_rows)?;
    let row_start = if x_flip {
        src.height() - dest_clip.right
    } else {
        dest_clip.left
    };
    let row_end = if x_flip {
        src.height() - dest_clip.left
    } else {
        dest_clip.right
    };
    let col_start = if y_flip {
        src.width() - dest_clip.bottom
    } else {
        dest_clip.top
    };
    let col_end = if y_flip {
        src.width() - dest_clip.top
    } else {
        dest_clip.bottom
    };
    // The destination row of the source column `col`: the rows are walked
    // downwards from the first, or upwards from the last when flipped.
    let dest_row_of = |col: i32| -> usize {
        let n = (col - col_start) as usize;
        if y_flip { result_rows - 1 - n } else { n }
    };
    let dest_col_of = |row: i32| -> usize {
        ((if x_flip {
            dest_clip.right - (row - row_start) - 1
        } else {
            row
        }) - dest_clip.left) as usize
    };

    if src.bpp() == 1 {
        dest_span.fill(0xff);
        for row in row_start..row_end {
            let src_scan = src.get_scanline(row);
            let dest_col = dest_col_of(row);
            for col in col_start..col_end {
                if !get_bit(&src_scan, col as usize) {
                    let at = dest_row_of(col) * dest_pitch + dest_col / 8;
                    if let Some(b) = dest_span.get_mut(at) {
                        *b &= !(1 << (7 - dest_col % 8));
                    }
                }
            }
        }
        return Some(trans_bitmap);
    }

    let bytes_per_pixel = (src.bpp() / 8) as usize;
    if !matches!(bytes_per_pixel, 1 | 3 | 4) {
        return None;
    }
    for row in row_start..row_end {
        let dest_offset = dest_col_of(row) * bytes_per_pixel;
        let src_scan = src.get_scanline(row);
        let src_scan = src_scan
            .get(col_start as usize * bytes_per_pixel..)
            .unwrap_or(&[]);
        for (col, src_pix) in (col_start..col_end).zip(src_scan.chunks_exact(bytes_per_pixel)) {
            let at = dest_row_of(col) * dest_pitch + dest_offset;
            if let Some(dest_pix) = dest_span.get_mut(at..at + bytes_per_pixel) {
                dest_pix.copy_from_slice(src_pix);
            }
        }
    }
    Some(trans_bitmap)
}

impl<'a> dyn DIBBase + 'a {
    /// `Realize`: a copy of the pixels in memory.
    pub fn realize(&self) -> Option<DIBitmap> {
        clip_to_internal(self, None)
    }

    /// `ClipTo`
    pub fn clip_to(&self, rect: &Rect) -> Option<DIBitmap> {
        clip_to_internal(self, Some(rect))
    }

    /// `ConvertTo`: `format` must be different from the existing format.
    /// Only supports kBgr and k8bppRgb.
    pub fn convert_to(&self, format: DibFormat) -> Option<DIBitmap> {
        convert_to(self, format)
    }

    /// `SwapXY`
    pub fn swap_xy(&self, x_flip: bool, y_flip: bool) -> Option<DIBitmap> {
        swap_xy(self, x_flip, y_flip)
    }

    /// `CloneAlphaMask`
    pub fn clone_alpha_mask(&self) -> Option<DIBitmap> {
        clone_alpha_mask(self)
    }

    /// `GetOverlapRect`
    #[allow(clippy::too_many_arguments)]
    pub fn get_overlap_rect(
        &self,
        dest_left: &mut i32,
        dest_top: &mut i32,
        width: &mut i32,
        height: &mut i32,
        src_width: i32,
        src_height: i32,
        src_left: &mut i32,
        src_top: &mut i32,
        clip_rect: Option<&Rect>,
    ) -> bool {
        get_overlap_rect(
            self.width(),
            self.height(),
            dest_left,
            dest_top,
            width,
            height,
            src_width,
            src_height,
            src_left,
            src_top,
            clip_rect,
        )
    }

    /// `StretchTo`: the bitmap stretched to `dest_width` by `dest_height`
    /// pixels (a negative size flips), of which the part in `clip` is made.
    pub fn stretch_to(
        &self,
        dest_width: i32,
        dest_height: i32,
        options: &ResampleOptions,
        clip: Option<&Rect>,
    ) -> Option<DIBitmap> {
        let mut clip_rect = Rect::new(0, 0, dest_width.wrapping_abs(), dest_height.wrapping_abs());
        if let Some(clip) = clip {
            clip_rect.intersect(clip);
        }

        if clip_rect.is_empty() {
            return None;
        }

        if dest_width == self.width() && dest_height == self.height() {
            return self.clip_to(&clip_rect);
        }

        let mut storer = BitmapStorer::new();
        let mut stretcher = ImageStretcher::new(self, dest_width, dest_height, clip_rect, *options);
        if stretcher.start(&mut storer) {
            stretcher.continue_(&mut storer, None);
        }

        storer.detach()
    }

    /// `TransformTo`: the bitmap, whose unit square `mt_dest` maps to the
    /// device, drawn in device pixels. Returns the bitmap and the position
    /// of its left top corner (`result_left`, `result_top`).
    pub fn transform_to(&self, mt_dest: &Matrix) -> (Option<DIBitmap>, i32, i32) {
        let mut transformer = ImageTransformer::new(self, mt_dest, ResampleOptions::new(), None);
        transformer.continue_(None);
        let result = *transformer.result();
        (transformer.detach_bitmap(), result.left, result.top)
    }
}

macro_rules! forward_dib_base {
    ($($ptr:tt)+) => {
        impl<T: DIBBase + ?Sized> DIBBase for $($ptr)+ {
            #[inline]
            fn width(&self) -> i32 {
                (**self).width()
            }
            #[inline]
            fn height(&self) -> i32 {
                (**self).height()
            }
            #[inline]
            fn pitch(&self) -> u32 {
                (**self).pitch()
            }
            #[inline]
            fn format(&self) -> DibFormat {
                (**self).format()
            }
            #[inline]
            fn palette(&self) -> PaletteSpan<'_> {
                (**self).palette()
            }
            #[inline]
            fn get_scanline(&self, line: i32) -> Scanline<'_> {
                (**self).get_scanline(line)
            }
            #[inline]
            fn get_buffer(&self) -> Scanline<'_> {
                (**self).get_buffer()
            }
            #[inline]
            fn skip_to_scanline(&self, line: i32, pause: Option<&mut dyn PauseIndicator>) -> bool {
                (**self).skip_to_scanline(line, pause)
            }
            #[inline]
            fn estimated_image_memory_burden(&self) -> usize {
                (**self).estimated_image_memory_burden()
            }
        }
    };
}

// A reference to a bitmap and a shared bitmap are bitmaps, so that what
// keeps its source (`CFX_ImageStretcher`, `CFX_ImageTransformer`, the image
// renderers) can keep either.
forward_dib_base!(&T);
forward_dib_base!(Rc<T>);

#[cfg(test)]
#[path = "dibbase_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "dibbase_stretch_tests.rs"]
mod stretch_tests;
