// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/dib/cfx_dibitmap.cpp, cfx_dibitmap.h,
// cfx_dibitmap_hwy.cpp

//! `CFX_DIBitmap`: a bitmap whose pixels are in memory.
//!
//! # What differs from the original
//!
//! - A bitmap over a buffer of the caller (`Create` with `pBuffer`) takes the
//!   buffer as a `Vec` ([`DIBitmap::create_with_buffer`]) and gives it back
//!   with [`DIBitmap::take_buffer`]: without `unsafe` there is no bitmap over
//!   memory that somebody else owns.
//! - The Highway kernels of `cfx_dibitmap_hwy.cpp` are bit-exact with the
//!   scalar loops they replace; the scalar loops are what is ported.
//! - What only the Skia build has is left out: the premultiplied format,
//!   `PreMultiply`, `UnPreMultiply`, `ScopedPremultiplier`,
//!   `GetPixelForTesting`.
//! - Where the original stops in a `CHECK` on its caller (a mask as the
//!   source of `CompositeBitmap`, a bitmap that is not kBgra for
//!   `SetRedFromAlpha`, ...), the function here does nothing and returns
//!   false where it has a result.

use fxcrt::Rect;

use super::dibbase::{self, DIBBase, DibSpan, PaletteSpan, Scanline, get_bit};
use super::fx_dib::{
    BlendMode, DibFormat, ResampleOptions, alpha_merge, argb_encode, argb_to_bgr_struct, fxargb_a,
    fxargb_b, fxargb_g, fxargb_r, fxrgb2gray,
};
use super::scanline_compositor::ScanlineCompositor;
use crate::calculate_pitch::{calculate_pitch8, calculate_pitch32};

/// `CFX_DIBitmap::PitchAndSize`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PitchAndSize {
    pub pitch: u32,
    pub size: u32,
}

/// `GetAllocSizeOrZero`
fn get_alloc_size_or_zero(size: u32) -> usize {
    (size as usize).checked_add(4).unwrap_or(0)
}

/// `kMallocSizeLimit` of fx_memory: an allocation of this many bytes or more
/// is refused.
const MALLOC_SIZE_LIMIT: usize = i32::MAX as usize - (1 << 12);

/// `FX_TryAlloc(uint8_t, size)`: `size` bytes that are 0, or nothing where
/// there is no memory for them or where they are more than the original
/// allocates at once.
pub(crate) fn try_alloc(size: usize) -> Option<Vec<u8>> {
    if size >= MALLOC_SIZE_LIMIT {
        return None;
    }
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(size).ok()?;
    buffer.resize(size, 0);
    Some(buffer)
}

/// `CFX_DIBitmap`
#[derive(Clone, Debug, Default)]
pub struct DIBitmap {
    format: DibFormat,
    width: i32,
    height: i32,
    pitch: u32,
    palette: Vec<u32>,
    /// `buffer_`. As in the original, four bytes more than the pixels need
    /// are allocated, so that a 32-bit read of the last 24-bit pixel stays
    /// inside.
    buffer: Option<Vec<u8>>,
}

impl DIBitmap {
    /// `CFX_DIBitmap::CFX_DIBitmap`: a bitmap without pixels, to be
    /// `create`d.
    pub fn new() -> Self {
        Self::default()
    }

    /// `pdfium::MakeRetain<CFX_DIBitmap>()` followed by `Create`: `None` if
    /// the bitmap cannot be made.
    pub fn with_size(width: i32, height: i32, format: DibFormat) -> Option<Self> {
        let mut bitmap = Self::new();
        bitmap.create(width, height, format).then_some(bitmap)
    }

    /// `Create(width, height, format)`. The pixels are zero.
    #[must_use]
    pub fn create(&mut self, width: i32, height: i32, format: DibFormat) -> bool {
        self.create_internal(width, height, format, None, 0)
    }

    /// `Create(width, height, format, pBuffer, pitch)`: a bitmap over the
    /// pixels in `buffer`, whose rows are `pitch` bytes apart (0: the pitch
    /// is calculated from the width and the format). Fails if the buffer is
    /// too small for it.
    #[must_use]
    pub fn create_with_buffer(
        &mut self,
        width: i32,
        height: i32,
        format: DibFormat,
        buffer: Vec<u8>,
        pitch: u32,
    ) -> bool {
        self.create_internal(width, height, format, Some(buffer), pitch)
    }

    fn create_internal(
        &mut self,
        width: i32,
        height: i32,
        format: DibFormat,
        buffer: Option<Vec<u8>>,
        pitch: u32,
    ) -> bool {
        self.buffer = None;
        self.format = format;
        self.width = 0;
        self.height = 0;
        self.pitch = 0;
        let Some(pitch_size) = Self::calculate_pitch_and_size(width, height, format, pitch) else {
            return false;
        };

        match buffer {
            Some(buffer) => {
                if buffer.len() < pitch_size.size as usize {
                    return false;
                }
                self.buffer = Some(buffer);
            }
            None => {
                let buffer_size = get_alloc_size_or_zero(pitch_size.size);
                if buffer_size == 0 {
                    return false;
                }
                let Some(buffer) = try_alloc(buffer_size) else {
                    return false;
                };
                self.buffer = Some(buffer);
            }
        }
        self.width = width;
        self.height = height;
        self.pitch = pitch_size.pitch;
        true
    }

    /// The pixels and what describes them leave the bitmap, which is empty
    /// afterwards. For a bitmap made by `create`, the vector is four bytes
    /// longer than `height * pitch`.
    pub fn take_buffer(&mut self) -> Option<Vec<u8>> {
        self.width = 0;
        self.height = 0;
        self.pitch = 0;
        self.buffer.take()
    }

    /// `Copy`: makes this bitmap, which must be empty, a copy of `source`.
    pub fn copy(&mut self, source: &dyn DIBBase) -> bool {
        if self.buffer.is_some() {
            return false;
        }

        if !self.create(source.width(), source.height(), source.format()) {
            return false;
        }

        self.set_palette(&source.palette());
        for row in 0..source.height() {
            let src = source.get_scanline(row);
            let dest = self.writable_scanline(row);
            let n = dest.len().min(src.len());
            dest[..n].copy_from_slice(&src[..n]);
        }
        true
    }

    /// `GetWidth`
    #[inline]
    pub fn width(&self) -> i32 {
        self.width
    }

    /// `GetHeight`
    #[inline]
    pub fn height(&self) -> i32 {
        self.height
    }

    /// `GetPitch`
    #[inline]
    pub fn pitch(&self) -> u32 {
        self.pitch
    }

    /// `GetFormat`
    #[inline]
    pub fn format(&self) -> DibFormat {
        self.format
    }

    /// `GetBPP`
    #[inline]
    pub fn bpp(&self) -> i32 {
        self.format.bpp()
    }

    /// `IsMaskFormat`
    #[inline]
    pub fn is_mask_format(&self) -> bool {
        self.format.is_mask()
    }

    /// `IsAlphaFormat`
    #[inline]
    pub fn is_alpha_format(&self) -> bool {
        self.format.is_alpha()
    }

    /// `HasPalette`
    #[inline]
    pub fn has_palette(&self) -> bool {
        !self.palette.is_empty()
    }

    /// `GetPaletteSpan`
    #[inline]
    pub fn palette_slice(&self) -> &[u32] {
        &self.palette
    }

    /// This bitmap as a `CFX_DIBBase`.
    #[inline]
    pub fn as_dib(&self) -> &dyn DIBBase {
        self
    }

    /// `GetBuffer`: empty if there are no pixels.
    #[inline]
    pub fn buffer(&self) -> &[u8] {
        match &self.buffer {
            Some(buffer) => {
                let size = self.height as usize * self.pitch as usize;
                buffer.get(..size).unwrap_or(buffer)
            }
            None => &[],
        }
    }

    /// `GetWritableBuffer`
    #[inline]
    pub fn writable_buffer(&mut self) -> &mut [u8] {
        let size = self.height as usize * self.pitch as usize;
        match &mut self.buffer {
            Some(buffer) => {
                if size <= buffer.len() {
                    &mut buffer[..size]
                } else {
                    buffer
                }
            }
            None => &mut [],
        }
    }

    /// `GetScanline`. The scanline includes unused space at the end, if any.
    /// Empty for a line that the bitmap does not have.
    #[inline]
    pub fn scanline(&self, line: i32) -> &[u8] {
        let pitch = self.pitch as usize;
        let Ok(line) = usize::try_from(line) else {
            return &[];
        };
        line.checked_mul(pitch)
            .and_then(|start| self.buffer().get(start..start + pitch))
            .unwrap_or(&[])
    }

    /// `GetWritableScanline`
    #[inline]
    pub fn writable_scanline(&mut self, line: i32) -> &mut [u8] {
        let pitch = self.pitch as usize;
        let Ok(line) = usize::try_from(line) else {
            return &mut [];
        };
        line.checked_mul(pitch)
            .and_then(|start| self.writable_buffer().get_mut(start..start + pitch))
            .unwrap_or(&mut [])
    }

    /// `GetEstimatedImageMemoryBurden`
    pub fn estimated_image_memory_burden(&self) -> usize {
        let mut result = self.as_dib().required_palette_size() * std::mem::size_of::<u32>();
        if self.buffer.is_some() {
            result += self.height as usize * self.pitch as usize;
        }
        result
    }

    /// `GetPaletteArgb`
    pub fn palette_argb(&self, index: i32) -> u32 {
        self.as_dib().palette_argb(index)
    }

    /// `BuildPalette`
    fn build_palette(&mut self) {
        if self.has_palette() {
            return;
        }

        if self.bpp() == 1 {
            self.palette = vec![0xff000000, 0xffffffff];
        } else if self.bpp() == 8 {
            self.palette = (0..256u32).map(|i| argb_encode(0xff, i, i, i)).collect();
        }
    }

    /// `SetPaletteArgb`
    pub fn set_palette_argb(&mut self, index: i32, color: u32) {
        // DCHECK((GetBPP() == 1 || GetBPP() == 8) && !IsMaskFormat()): a
        // bitmap of another format has no palette to set.
        if !((self.bpp() == 1 || self.bpp() == 8) && !self.is_mask_format()) {
            return;
        }
        self.build_palette();
        if let Some(entry) = usize::try_from(index)
            .ok()
            .and_then(|i| self.palette.get_mut(i))
        {
            *entry = color;
        }
    }

    /// `FindPalette`
    fn find_palette(&self, color: u32) -> i32 {
        debug_assert!((self.bpp() == 1 || self.bpp() == 8) && !self.is_mask_format());
        if self.has_palette() {
            let palsize = 1usize << self.bpp();
            return self
                .palette
                .iter()
                .take(palsize)
                .position(|&entry| entry == color)
                .map_or(-1, |i| i as i32);
        }

        if self.bpp() == 1 {
            return i32::from(color as u8 == 0xff);
        }
        i32::from(color as u8)
    }

    /// `SetPalette`: copies into the internally-owned palette.
    pub fn set_palette(&mut self, src_palette: &[u32]) {
        self.take_palette(src_palette.to_vec());
    }

    /// `TakePalette`: moves the palette into the internally-owned palette.
    pub fn take_palette(&mut self, src_palette: Vec<u32>) {
        if src_palette.is_empty() || self.bpp() > 8 {
            self.palette.clear();
            return;
        }

        self.palette = src_palette;
        let pal_size = 1usize << self.bpp();
        self.palette.resize(pal_size, 0);
    }

    /// `Realize`
    pub fn realize(&self) -> Option<DIBitmap> {
        self.as_dib().realize()
    }

    /// `ClipTo`
    pub fn clip_to(&self, rect: &Rect) -> Option<DIBitmap> {
        self.as_dib().clip_to(rect)
    }

    /// `ConvertTo`
    pub fn convert_to(&self, format: DibFormat) -> Option<DIBitmap> {
        self.as_dib().convert_to(format)
    }

    /// `StretchTo`
    pub fn stretch_to(
        &self,
        dest_width: i32,
        dest_height: i32,
        options: &ResampleOptions,
        clip: Option<&Rect>,
    ) -> Option<DIBitmap> {
        self.as_dib()
            .stretch_to(dest_width, dest_height, options, clip)
    }

    /// `TransformTo`
    pub fn transform_to(&self, mt_dest: &fxcrt::Matrix) -> (Option<DIBitmap>, i32, i32) {
        self.as_dib().transform_to(mt_dest)
    }

    /// `SwapXY`
    pub fn swap_xy(&self, x_flip: bool, y_flip: bool) -> Option<DIBitmap> {
        self.as_dib().swap_xy(x_flip, y_flip)
    }

    /// `CloneAlphaMask`
    pub fn clone_alpha_mask(&self) -> Option<DIBitmap> {
        self.as_dib().clone_alpha_mask()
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
        dibbase::get_overlap_rect(
            self.width,
            self.height,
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

    /// `Clear`: fills the bitmap with `color`.
    pub fn clear(&mut self, color: u32) {
        if self.buffer.is_none() {
            return;
        }
        let width = self.width as usize;
        match self.format {
            DibFormat::Invalid => {}
            DibFormat::Mask1bpp => {
                let value = if color & 0xff000000 != 0 { 0xff } else { 0 };
                self.writable_buffer().fill(value);
            }
            DibFormat::Rgb1bpp => {
                let value = if self.find_palette(color) != 0 {
                    0xff
                } else {
                    0
                };
                self.writable_buffer().fill(value);
            }
            DibFormat::Mask8bpp => {
                self.writable_buffer().fill((color >> 24) as u8);
            }
            DibFormat::Rgb8bpp => {
                // An index that is not found is -1, which fills with 0xff.
                let value = self.find_palette(color) as u8;
                self.writable_buffer().fill(value);
            }
            DibFormat::Bgr => {
                let bgr = argb_to_bgr_struct(color);
                if bgr.red == bgr.green && bgr.green == bgr.blue {
                    self.writable_buffer().fill(bgr.red);
                } else {
                    for row in 0..self.height {
                        for pixel in self
                            .writable_scanline(row)
                            .as_chunks_mut::<3>()
                            .0
                            .iter_mut()
                            .take(width)
                        {
                            pixel[0] = bgr.blue;
                            pixel[1] = bgr.green;
                            pixel[2] = bgr.red;
                        }
                    }
                }
            }
            DibFormat::Bgrx | DibFormat::Bgra => {
                let bytes = color.to_le_bytes();
                for row in 0..self.height {
                    for pixel in self
                        .writable_scanline(row)
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .take(width)
                    {
                        pixel.copy_from_slice(&bytes);
                    }
                }
            }
        }
    }

    /// `TransferBitmap`: copies `width` by `height` pixels of `source`, from
    /// (`src_left`, `src_top`) of it, to the left top corner of this bitmap,
    /// converting them to its format.
    pub fn transfer_bitmap(
        &mut self,
        mut width: i32,
        mut height: i32,
        source: &dyn DIBBase,
        mut src_left: i32,
        mut src_top: i32,
    ) -> bool {
        if self.buffer.is_none() {
            return false;
        }

        let mut dest_left = 0;
        let mut dest_top = 0;
        if !self.get_overlap_rect(
            &mut dest_left,
            &mut dest_top,
            &mut width,
            &mut height,
            source.width(),
            source.height(),
            &mut src_left,
            &mut src_top,
            None,
        ) {
            return true;
        }

        let dest_format = self.format;
        let src_format = source.format();
        if dest_format != src_format {
            // CHECK_EQ(src_left, 0); CHECK_EQ(src_top, 0);
            if src_left != 0 || src_top != 0 {
                return false;
            }
            return self.transfer_with_unequal_formats(
                dest_format,
                dest_left,
                dest_top,
                width,
                height,
                source,
            );
        }

        if self.bpp() != 1 {
            self.transfer_with_multiple_bpp(
                dest_left, dest_top, width, height, source, src_left, src_top,
            );
            return true;
        }

        self.transfer_equal_formats_one_bpp(
            dest_left, dest_top, width, height, source, src_left, src_top,
        );
        true
    }

    /// `TransferWithUnequalFormats`
    fn transfer_with_unequal_formats(
        &mut self,
        mut dest_format: DibFormat,
        dest_left: i32,
        dest_top: i32,
        width: i32,
        height: i32,
        source: &dyn DIBBase,
    ) -> bool {
        if self.has_palette() {
            return false;
        }

        if self.bpp() == 8 {
            dest_format = DibFormat::Mask8bpp;
        }

        // FX_SAFE_UINT32 offset = dest_left; offset *= GetBPP(); offset /= 8;
        let Some(offset) = u32::try_from(dest_left)
            .ok()
            .and_then(|l| l.checked_mul(self.bpp() as u32))
        else {
            return false;
        };
        let offset = (offset / 8) as usize;

        let pitch = self.pitch;
        let start = (dest_top as usize)
            .wrapping_mul(pitch as usize)
            .wrapping_add(offset);
        let Some(dest_buf) = self.writable_buffer().get_mut(start..) else {
            return false;
        };
        let dest_palette =
            dibbase::convert_buffer(dest_format, dest_buf, pitch, width, height, source);
        debug_assert!(dest_palette.is_empty());
        true
    }

    /// `TransferWithMultipleBPP`
    #[allow(clippy::too_many_arguments)]
    fn transfer_with_multiple_bpp(
        &mut self,
        dest_left: i32,
        dest_top: i32,
        width: i32,
        height: i32,
        source: &dyn DIBBase,
        src_left: i32,
        src_top: i32,
    ) {
        let bytes_per_pixel = (self.bpp() / 8) as usize;
        let dest_row_offset = dest_left as usize * bytes_per_pixel;
        let src_row_offset = src_left as usize * bytes_per_pixel;
        let bytes_to_copy = width as usize * bytes_per_pixel;
        for row in 0..height {
            let src_scan = source.get_scanline(src_top + row);
            let Some(src_span) = src_scan.get(src_row_offset..src_row_offset + bytes_to_copy)
            else {
                continue;
            };
            let dest_scan = self.writable_scanline(dest_top + row);
            if let Some(dest_span) =
                dest_scan.get_mut(dest_row_offset..dest_row_offset + bytes_to_copy)
            {
                dest_span.copy_from_slice(src_span);
            }
        }
    }

    /// `TransferEqualFormatsOneBPP`
    #[allow(clippy::too_many_arguments)]
    fn transfer_equal_formats_one_bpp(
        &mut self,
        dest_left: i32,
        dest_top: i32,
        width: i32,
        height: i32,
        source: &dyn DIBBase,
        src_left: i32,
        src_top: i32,
    ) {
        for row in 0..height {
            let src_scan = source.get_scanline(src_top + row);
            let dest_scan = self.writable_scanline(dest_top + row);
            for col in 0..width {
                let src_idx = (src_left + col) as usize;
                let dest_idx = (dest_left + col) as usize;
                let Some(dest) = dest_scan.get_mut(dest_idx / 8) else {
                    break;
                };
                if get_bit(&src_scan, src_idx) {
                    *dest |= 1 << (7 - dest_idx % 8);
                } else {
                    *dest &= !(1 << (7 - dest_idx % 8));
                }
            }
        }
    }

    /// `SetRedFromAlpha`: requires the bitmap to be kBgra.
    pub fn set_red_from_alpha(&mut self) {
        if self.format != DibFormat::Bgra || self.buffer.is_none() {
            return;
        }
        let width = self.width as usize;
        for row in 0..self.height {
            for pixel in self
                .writable_scanline(row)
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .take(width)
            {
                pixel[2] = pixel[3];
            }
        }
    }

    /// `SetUniformOpaqueAlpha`: requires the bitmap to be kBgra.
    pub fn set_uniform_opaque_alpha(&mut self) {
        if self.format != DibFormat::Bgra || self.buffer.is_none() {
            return;
        }
        let width = self.width as usize;
        for row in 0..self.height {
            for pixel in self
                .writable_scanline(row)
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .take(width)
            {
                pixel[3] = 0xff;
            }
        }
    }

    /// `MultiplyAlphaMask`: multiplies the alpha of every pixel with the
    /// pixel of `mask`, a k8bppMask bitmap of the same size. A kBgrx bitmap
    /// becomes kBgra.
    pub fn multiply_alpha_mask(&mut self, mask: &DIBitmap) -> bool {
        if self.width != mask.width()
            || self.height != mask.height()
            || mask.format() != DibFormat::Mask8bpp
            || self.buffer.is_none()
        {
            return false;
        }
        let width = self.width as usize;

        if self.format == DibFormat::Bgrx {
            if !self.convert_format(DibFormat::Bgra) {
                return false;
            }

            for row in 0..self.height {
                let mask_scan = mask.scanline(row);
                let dest_scan = self.writable_scanline(row);
                for (dest, m) in dest_scan
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .take(width)
                    .zip(mask_scan)
                {
                    // Since the `dest_scan` value always starts out as 255 in
                    // this case, simplify 255 * x / 255.
                    dest[3] = *m;
                }
            }
            return true;
        }

        if self.format != DibFormat::Bgra {
            return false;
        }
        for row in 0..self.height {
            let mask_scan = mask.scanline(row);
            let dest_scan = self.writable_scanline(row);
            // MultiplyAlphaMaskSimd
            for (dest, m) in dest_scan
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .take(width)
                .zip(mask_scan)
            {
                dest[3] = (u32::from(dest[3]) * u32::from(*m) / 255) as u8;
            }
        }
        true
    }

    /// `MultiplyAlpha`: multiplies the alpha of every pixel with `alpha`,
    /// which is from 0 to 1. The bitmap becomes kBgra.
    pub fn multiply_alpha(&mut self, alpha: f32) -> bool {
        // CHECK_GE(alpha, 0.0f); CHECK_LE(alpha, 1.0f); CHECK(!IsMaskFormat());
        if !(0.0..=1.0).contains(&alpha) || self.is_mask_format() {
            return false;
        }

        if alpha == 1.0 {
            return true;
        }

        if self.buffer.is_none() {
            return false;
        }

        if !self.convert_format(DibFormat::Bgra) {
            return false;
        }

        let bitmap_alpha = u32::from((alpha * 255.0) as u8);
        let width = self.width as usize;
        for row in 0..self.height {
            // MultiplyAlphaSimd
            for pixel in self
                .writable_scanline(row)
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .take(width)
            {
                pixel[3] = (u32::from(pixel[3]) * bitmap_alpha / 255) as u8;
            }
        }
        true
    }

    /// `ConvertColorScale`: makes the bitmap gray. When `is_white_on_black`
    /// is true, the foreground is white and the background is black. When
    /// it is false, the colours are flipped.
    pub fn convert_color_scale(&mut self, is_white_on_black: bool) {
        if self.buffer.is_none() || self.is_mask_format() {
            return;
        }

        if self.bpp() <= 8 {
            if !is_white_on_black && !self.has_palette() {
                return;
            }

            self.build_palette();
            let size = 1usize << self.bpp();
            for entry in self.palette.iter_mut().take(size) {
                let mut gray = fxrgb2gray(
                    i32::from(fxargb_r(*entry)),
                    i32::from(fxargb_g(*entry)),
                    i32::from(fxargb_b(*entry)),
                );
                if !is_white_on_black {
                    gray = 255 - gray;
                }
                let gray = gray as u32;
                *entry = argb_encode(0xff, gray, gray, gray);
            }
            return;
        }

        let comps = (self.bpp() / 8) as usize;
        let width = self.width as usize;
        for row in 0..self.height {
            for pixel in self
                .writable_scanline(row)
                .chunks_exact_mut(comps)
                .take(width)
            {
                let gray = fxrgb2gray(
                    i32::from(pixel[2]),
                    i32::from(pixel[1]),
                    i32::from(pixel[0]),
                ) as u8;
                pixel[0] = gray;
                pixel[1] = gray;
                pixel[2] = gray;
            }
        }
    }

    /// `CalculatePitchAndSize`. `width` and `height` must be greater than 0,
    /// and `format` must have a valid bits per pixel count. If `pitch` is
    /// zero, the actual pitch is calculated from `width` and `format`; if it
    /// is not, it is the actual pitch. Returns the pitch and the size, or
    /// `None` on failure.
    pub fn calculate_pitch_and_size(
        width: i32,
        height: i32,
        format: DibFormat,
        mut pitch: u32,
    ) -> Option<PitchAndSize> {
        if width <= 0 || height <= 0 {
            return None;
        }
        let bpp = format.bpp();
        if bpp == 0 {
            return None;
        }
        if pitch == 0 {
            pitch = calculate_pitch32(bpp, width)?;
        } else {
            let actual_pitch = calculate_pitch8(bpp as u32, 1, width)?;
            if pitch < actual_pitch {
                return None;
            }
        }
        let size = pitch.checked_mul(height as u32)?;
        Some(PitchAndSize { pitch, size })
    }

    /// `CompositeBitmap(dest_left, dest_top, width, height, source, src_left,
    /// src_top, blend_type)`
    #[allow(clippy::too_many_arguments)]
    pub fn composite_bitmap_simple(
        &mut self,
        dest_left: i32,
        dest_top: i32,
        width: i32,
        height: i32,
        source: &dyn DIBBase,
        src_left: i32,
        src_top: i32,
        blend_type: BlendMode,
    ) -> bool {
        self.composite_bitmap(
            dest_left, dest_top, width, height, source, src_left, src_top, blend_type, None, None,
            false,
        )
    }

    /// `CompositeBitmap`: composites `width` by `height` pixels of `source`,
    /// which is not a mask, from (`src_left`, `src_top`) of it, to
    /// (`dest_left`, `dest_top`) of this bitmap. `clip_mask`, if there is
    /// one, has the coverage of the pixels of `clip_rect`.
    #[allow(clippy::too_many_arguments)]
    pub fn composite_bitmap(
        &mut self,
        mut dest_left: i32,
        mut dest_top: i32,
        mut width: i32,
        mut height: i32,
        source: &dyn DIBBase,
        mut src_left: i32,
        mut src_top: i32,
        blend_type: BlendMode,
        clip_rect: Option<&Rect>,
        clip_mask: Option<&DIBitmap>,
        rgb_byte_order: bool,
    ) -> bool {
        // Should have called CompositeMask().
        if source.is_mask_format() {
            return false;
        }

        if self.buffer.is_none() {
            return false;
        }

        if self.bpp() < 8 {
            return false;
        }

        if !self.get_overlap_rect(
            &mut dest_left,
            &mut dest_top,
            &mut width,
            &mut height,
            source.width(),
            source.height(),
            &mut src_left,
            &mut src_top,
            clip_rect,
        ) {
            return true;
        }

        let clip_box = match (clip_mask, clip_rect) {
            (Some(_), Some(clip_rect)) => *clip_rect,
            _ => Rect::default(),
        };
        let mut compositor = ScanlineCompositor::new();
        {
            let src_palette = source.palette();
            if !compositor.init(
                self.format,
                source.format(),
                &src_palette,
                0,
                blend_type,
                rgb_byte_order,
            ) {
                return false;
            }
        }
        let dest_bytes_per_pixel = (self.bpp() / 8) as usize;
        let src_bytes_per_pixel = (source.bpp() / 8) as usize;

        let is_rgb = src_bytes_per_pixel > 1;
        if !is_rgb && !source.has_palette() {
            return false;
        }

        for row in 0..height {
            let src_scan = source.get_scanline(src_top + row);
            let src_scan = src_scan
                .get(src_left as usize * src_bytes_per_pixel..)
                .unwrap_or(&[]);
            let clip_scan =
                clip_mask.map(|mask| clip_scanline(mask, &clip_box, dest_left, dest_top, row));
            let dest_scan = self.writable_scanline(dest_top + row);
            let dest_scan = dest_scan
                .get_mut(dest_left as usize * dest_bytes_per_pixel..)
                .unwrap_or(&mut []);
            if is_rgb {
                compositor.composite_rgb_bitmap_line(dest_scan, src_scan, width, clip_scan);
            } else {
                compositor
                    .composite_pal_bitmap_line(dest_scan, src_scan, src_left, width, clip_scan);
            }
        }
        true
    }

    /// `CompositeMask(dest_left, dest_top, width, height, pMask, color,
    /// src_left, src_top, blend_type)`
    #[allow(clippy::too_many_arguments)]
    pub fn composite_mask_simple(
        &mut self,
        dest_left: i32,
        dest_top: i32,
        width: i32,
        height: i32,
        mask: &dyn DIBBase,
        color: u32,
        src_left: i32,
        src_top: i32,
        blend_type: BlendMode,
    ) -> bool {
        self.composite_mask(
            dest_left, dest_top, width, height, mask, color, src_left, src_top, blend_type, None,
            None, false,
        )
    }

    /// `CompositeMask`: composites `color` through `width` by `height`
    /// pixels of `mask`, a 1bpp or 8bpp mask, from (`src_left`, `src_top`)
    /// of it, to (`dest_left`, `dest_top`) of this bitmap.
    #[allow(clippy::too_many_arguments)]
    pub fn composite_mask(
        &mut self,
        mut dest_left: i32,
        mut dest_top: i32,
        mut width: i32,
        mut height: i32,
        mask: &dyn DIBBase,
        color: u32,
        mut src_left: i32,
        mut src_top: i32,
        blend_type: BlendMode,
        clip_rect: Option<&Rect>,
        clip_mask: Option<&DIBitmap>,
        rgb_byte_order: bool,
    ) -> bool {
        // Should have called CompositeBitmap().
        if !mask.is_mask_format() {
            return false;
        }

        if self.buffer.is_none() {
            return false;
        }

        if self.bpp() < 8 {
            return false;
        }

        if !self.get_overlap_rect(
            &mut dest_left,
            &mut dest_top,
            &mut width,
            &mut height,
            mask.width(),
            mask.height(),
            &mut src_left,
            &mut src_top,
            clip_rect,
        ) {
            return true;
        }

        let src_alpha = fxargb_a(color);
        if src_alpha == 0 {
            return true;
        }

        let clip_box = match (clip_mask, clip_rect) {
            (Some(_), Some(clip_rect)) => *clip_rect,
            _ => Rect::default(),
        };

        let src_bpp = mask.bpp();
        let bytes_per_pixel = (self.bpp() / 8) as usize;
        let mut compositor = ScanlineCompositor::new();
        if !compositor.init(
            self.format,
            mask.format(),
            &[],
            color,
            blend_type,
            rgb_byte_order,
        ) {
            return false;
        }
        for row in 0..height {
            let src_scan = mask.get_scanline(src_top + row);
            let clip_scan =
                clip_mask.map(|clip| clip_scanline(clip, &clip_box, dest_left, dest_top, row));
            let dest_scan = self.writable_scanline(dest_top + row);
            let dest_scan = dest_scan
                .get_mut(dest_left as usize * bytes_per_pixel..)
                .unwrap_or(&mut []);
            if src_bpp == 1 {
                compositor
                    .composite_bit_mask_line(dest_scan, &src_scan, src_left, width, clip_scan);
            } else {
                compositor.composite_byte_mask_line(
                    dest_scan,
                    src_scan.get(src_left as usize..).unwrap_or(&[]),
                    width,
                    clip_scan,
                );
            }
        }
        true
    }

    /// `CompositeOneBPPMask`: sets the bits of this 1bpp bitmap that are
    /// set in `source`.
    #[allow(clippy::too_many_arguments)]
    pub fn composite_one_bpp_mask(
        &mut self,
        mut dest_left: i32,
        mut dest_top: i32,
        mut width: i32,
        mut height: i32,
        source: &dyn DIBBase,
        mut src_left: i32,
        mut src_top: i32,
    ) {
        if self.bpp() != 1 {
            return;
        }

        if !self.get_overlap_rect(
            &mut dest_left,
            &mut dest_top,
            &mut width,
            &mut height,
            source.width(),
            source.height(),
            &mut src_left,
            &mut src_top,
            None,
        ) {
            return;
        }

        for row in 0..height {
            let src_scan = source.get_scanline(src_top + row);
            let dest_scan = self.writable_scanline(dest_top + row);
            for col in 0..width {
                let src_idx = (src_left + col) as usize;
                let dest_idx = (dest_left + col) as usize;
                if get_bit(&src_scan, src_idx)
                    && let Some(dest) = dest_scan.get_mut(dest_idx / 8)
                {
                    *dest |= 1 << (7 - dest_idx % 8);
                }
            }
        }
    }

    /// `CompositeRect`: composites a rectangle of `color` onto the bitmap.
    pub fn composite_rect(
        &mut self,
        left: i32,
        top: i32,
        width: i32,
        height: i32,
        color: u32,
    ) -> bool {
        if self.buffer.is_none() {
            return false;
        }

        let src_alpha = i32::from(fxargb_a(color));
        if src_alpha == 0 {
            return true;
        }

        let mut rect = Rect::new(
            left,
            top,
            left.wrapping_add(width),
            top.wrapping_add(height),
        );
        rect.intersect_ltrb(0, 0, self.width, self.height);
        if rect.is_empty() {
            return true;
        }

        if rect.left < 0 {
            return false;
        }
        let width = rect.width() as usize;
        let rect_left = rect.left as usize;
        // `color_p`: the bytes of the colour in memory, blue first.
        let color_p = color.to_le_bytes();
        if self.bpp() == 8 {
            let gray = if self.is_mask_format() {
                255
            } else {
                fxrgb2gray(
                    i32::from(color_p[2]),
                    i32::from(color_p[1]),
                    i32::from(color_p[0]),
                ) as u8
            };
            for row in rect.top..rect.bottom {
                let Some(dest_span) = self
                    .writable_scanline(row)
                    .get_mut(rect_left..rect_left + width)
                else {
                    continue;
                };
                if src_alpha == 255 {
                    dest_span.fill(gray);
                } else {
                    for pixel in dest_span {
                        *pixel = alpha_merge(i32::from(*pixel), i32::from(gray), src_alpha) as u8;
                    }
                }
            }
            return true;
        }
        if self.bpp() == 1 {
            let left_shift = rect.left % 8;
            let right_shift = rect.right % 8;
            let new_width = rect.right / 8 - rect.left / 8;
            let mut index = 0;
            if self.has_palette() {
                for i in 0..2 {
                    if self.palette.get(i) == Some(&color) {
                        index = i;
                    }
                }
            } else {
                index = usize::from(color as u8 == 0xff);
            }
            let pitch = self.pitch as usize;
            // The byte after the last of a row whose right edge is on a byte
            // boundary is read and written by the original; it is the first
            // byte of the next row, or of the four spare bytes after the
            // last row.
            let Some(buffer) = self.buffer.as_mut() else {
                return false;
            };
            for row in rect.top..rect.bottom {
                let row_start = row as usize * pitch;
                let top_at = row_start + (rect.left / 8) as usize;
                let top_r_at = row_start + (rect.right / 8) as usize;
                if top_r_at >= buffer.len() {
                    continue;
                }
                let left_flag = buffer[top_at] & (255u32 << (8 - left_shift)) as u8;
                let right_flag = buffer[top_r_at] & (255u8 >> right_shift);
                if new_width != 0 {
                    let fill = if index != 0 { 255 } else { 0 };
                    buffer[top_at + 1..top_at + new_width as usize].fill(fill);
                    if index == 0 {
                        buffer[top_at] &= left_flag;
                        buffer[top_r_at] &= right_flag;
                    } else {
                        buffer[top_at] |= !left_flag;
                        buffer[top_r_at] |= !right_flag;
                    }
                } else if index == 0 {
                    buffer[top_at] &= left_flag | right_flag;
                } else {
                    buffer[top_at] |= !(left_flag | right_flag);
                }
            }
            return true;
        }

        if self.bpp() < 24 {
            return false;
        }
        let bytes_per_pixel = (self.bpp() / 8) as usize;
        let is_alpha = self.is_alpha_format();
        let dest_row_offset = rect_left * bytes_per_pixel;
        if src_alpha == 255 {
            for row in rect.top..rect.bottom {
                let dest_scan = self.writable_scanline(row);
                let dest_scan = dest_scan.get_mut(dest_row_offset..).unwrap_or(&mut []);
                for pixel in dest_scan.chunks_exact_mut(bytes_per_pixel).take(width) {
                    pixel.copy_from_slice(&color_p[..bytes_per_pixel]);
                }
            }
            return true;
        }
        if is_alpha {
            for row in rect.top..rect.bottom {
                let dest_scan = self.writable_scanline(row);
                let dest_scan = dest_scan.get_mut(dest_row_offset..).unwrap_or(&mut []);
                for dest in dest_scan.as_chunks_mut::<4>().0.iter_mut().take(width) {
                    let back_alpha = i32::from(dest[3]);
                    if back_alpha == 0 {
                        dest[0] = color_p[0];
                        dest[1] = color_p[1];
                        dest[2] = color_p[2];
                        dest[3] = src_alpha as u8;
                        continue;
                    }
                    let dest_alpha = (back_alpha + src_alpha - back_alpha * src_alpha / 255) as u8;
                    let alpha_ratio = src_alpha * 255 / i32::from(dest_alpha);
                    dest[0] =
                        alpha_merge(i32::from(dest[0]), i32::from(color_p[0]), alpha_ratio) as u8;
                    dest[1] =
                        alpha_merge(i32::from(dest[1]), i32::from(color_p[1]), alpha_ratio) as u8;
                    dest[2] =
                        alpha_merge(i32::from(dest[2]), i32::from(color_p[2]), alpha_ratio) as u8;
                    dest[3] = dest_alpha;
                }
            }
            return true;
        }

        for row in rect.top..rect.bottom {
            let dest_scan = self.writable_scanline(row);
            let dest_scan = dest_scan.get_mut(dest_row_offset..).unwrap_or(&mut []);
            for pixel in dest_scan.chunks_exact_mut(bytes_per_pixel).take(width) {
                for (comps, dest) in pixel.iter_mut().enumerate() {
                    if comps == 3 {
                        *dest = 255;
                        continue;
                    }
                    *dest =
                        alpha_merge(i32::from(*dest), i32::from(color_p[comps]), src_alpha) as u8;
                }
            }
        }
        true
    }

    /// `Populate8bbpMaskFrom1bppSpan`: fills this k8bppMask bitmap from 1bpp
    /// rows that are `src_pitch` bytes apart.
    pub fn populate_8bpp_mask_from_1bpp_span(&mut self, src_span: &[u8], src_pitch: u32) {
        if self.format != DibFormat::Mask8bpp {
            return;
        }
        let width = self.width as usize;
        let src_pitch = src_pitch as usize;
        for row in 0..self.height {
            let src_row = src_span.get(row as usize * src_pitch..).unwrap_or(&[]);
            let dest_row = self.writable_scanline(row);
            for (n, dest) in dest_row.iter_mut().take(width).enumerate() {
                *dest = if get_bit(src_row, n) { 255 } else { 0 };
            }
        }
    }

    /// `PopulateFromSpan`: fills this bitmap from rows of its own format
    /// that are `src_pitch` bytes apart.
    pub fn populate_from_span(&mut self, src_span: &[u8], src_pitch: u32) {
        self.writable_buffer().fill(0);
        let rowbytes = src_pitch.min(self.pitch) as usize;
        let src_pitch = src_pitch as usize;
        for row in 0..self.height {
            let Some(src_row) = src_span
                .get(row as usize * src_pitch..)
                .and_then(|s| s.get(..rowbytes))
            else {
                break;
            };
            self.writable_scanline(row)[..rowbytes].copy_from_slice(src_row);
        }
    }

    /// `ConvertFormat`: converts the pixels to `dest_format`, which is
    /// k8bppMask, kBgra or kBgr.
    pub fn convert_format(&mut self, dest_format: DibFormat) -> bool {
        // CHECK(pdfium::Contains(kAllowedDestFormats, dest_format));
        if !matches!(
            dest_format,
            DibFormat::Mask8bpp | DibFormat::Bgra | DibFormat::Bgr
        ) {
            return false;
        }

        if dest_format == self.format {
            return true;
        }

        match dest_format {
            DibFormat::Mask8bpp => {
                if self.format == DibFormat::Rgb8bpp && !self.has_palette() {
                    self.format = DibFormat::Mask8bpp;
                    return true;
                }
            }
            DibFormat::Bgra if self.format == DibFormat::Bgrx => {
                self.format = DibFormat::Bgra;
                self.set_uniform_opaque_alpha();
                return true;
            }
            _ => {}
        }

        let Some(pitch_size) =
            Self::calculate_pitch_and_size(self.width, self.height, dest_format, 0)
        else {
            return false;
        };

        let dest_buf_size = get_alloc_size_or_zero(pitch_size.size);
        if dest_buf_size == 0 {
            return false;
        }

        let Some(mut dest_buf) = try_alloc(dest_buf_size) else {
            return false;
        };
        let dest_pitch = pitch_size.pitch;
        if dest_format == DibFormat::Bgra {
            dest_buf.fill(0xff);
        }
        self.palette = dibbase::convert_buffer(
            dest_format,
            &mut dest_buf,
            dest_pitch,
            self.width,
            self.height,
            &*self,
        );

        self.buffer = Some(dest_buf);
        self.format = dest_format;
        self.pitch = dest_pitch;
        true
    }
}

/// `clip_mask->GetScanline(dest_top + row - clip_box.top).subspan(dest_left -
/// clip_box.left)`: the bytes of the clip mask, whose first pixel is at the
/// top left of `clip_box`, for row `row` of what is composited from
/// (`dest_left`, `dest_top`) on. Nothing where the mask has no such pixels.
fn clip_scanline<'a>(
    mask: &'a DIBitmap,
    clip_box: &Rect,
    dest_left: i32,
    dest_top: i32,
    row: i32,
) -> &'a [u8] {
    let line = i64::from(dest_top) + i64::from(row) - i64::from(clip_box.top);
    let start = i64::from(dest_left) - i64::from(clip_box.left);
    match (i32::try_from(line), usize::try_from(start)) {
        (Ok(line), Ok(start)) => mask.scanline(line).get(start..).unwrap_or(&[]),
        _ => &[],
    }
}

impl DIBBase for DIBitmap {
    #[inline]
    fn width(&self) -> i32 {
        self.width
    }
    #[inline]
    fn height(&self) -> i32 {
        self.height
    }
    #[inline]
    fn pitch(&self) -> u32 {
        self.pitch
    }
    #[inline]
    fn format(&self) -> DibFormat {
        self.format
    }
    #[inline]
    fn palette(&self) -> PaletteSpan<'_> {
        DibSpan::Plain(&self.palette)
    }
    #[inline]
    fn get_scanline(&self, line: i32) -> Scanline<'_> {
        DibSpan::Plain(self.scanline(line))
    }
    #[inline]
    fn get_buffer(&self) -> Scanline<'_> {
        DibSpan::Plain(self.buffer())
    }
    fn estimated_image_memory_burden(&self) -> usize {
        DIBitmap::estimated_image_memory_burden(self)
    }
}

#[cfg(test)]
#[path = "dibitmap_tests.rs"]
mod tests;
