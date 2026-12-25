//----------------------------------------------------------------------------
// Anti-Grain Geometry - Version 2.3
// Copyright (C) 2002-2005 Maxim Shemanarev (http://www.antigrain.com)
//
// Permission to copy, use, modify, sell and distribute this software
// is granted provided this copyright notice appears in all copies.
// This software is provided "as is" without express or implied
// warranty, and with no claim as to its suitability for any purpose.
//
//----------------------------------------------------------------------------
// Contact: mcseem@antigrain.com
//          mcseemagg@yahoo.com
//          http://www.antigrain.com
//----------------------------------------------------------------------------
//
// Ported from PDFium: third_party/agg23/agg_pixfmt_gray.h

use core::marker::PhantomData;

use crate::color_gray::Gray8;
use crate::renderer_base::PixelFormat;
use crate::rendering_buffer::{RenderingBuffer, RowData, SpanData};

/// The `Blender` concept of `pixel_formats_gray`. The colors of PDFium's
/// copy are `gray8` only, so the pixels are bytes.
pub trait Blender {
    /// `blend_pix`: mixes the value `cv` into the pixel `p` with the weight
    /// `alpha`, 0 to 255. `cover` is not used by `blender_gray`.
    fn blend_pix(p: &mut u8, cv: u32, alpha: u32, cover: u32);
}

/// `blender_gray`
#[derive(Debug, Clone, Copy, Default)]
pub struct BlenderGray<ColorT>(PhantomData<ColorT>);

impl BlenderGray<Gray8> {
    /// `blender_gray::base_shift`
    pub const BASE_SHIFT: u32 = Gray8::BASE_SHIFT;
}

impl Blender for BlenderGray<Gray8> {
    /// `blender_gray::blend_pix`: in `calc_type`, which is unsigned and
    /// wraps when `cv` is less than the pixel.
    #[inline]
    fn blend_pix(p: &mut u8, cv: u32, alpha: u32, _cover: u32) {
        let old = u32::from(*p);
        *p = (cv
            .wrapping_sub(old)
            .wrapping_mul(alpha)
            .wrapping_add(old << Gray8::BASE_SHIFT)
            >> Gray8::BASE_SHIFT) as u8;
    }
}

/// `pixel_formats_gray`: the pixels of a rendering buffer as gray values, of
/// which each pixel has `STEP` bytes and the gray one is the byte `OFFSET`.
///
/// As in the original, nothing is clipped here; that is the work of
/// `renderer_base`. What falls outside the buffer is not written.
#[derive(Debug)]
pub struct PixelFormatsGray<'r, 'a, B, const STEP: usize = 1, const OFFSET: usize = 0> {
    rbuf: &'r mut RenderingBuffer<'a>,
    blender: PhantomData<B>,
}

impl<'r, 'a, B: Blender, const STEP: usize, const OFFSET: usize>
    PixelFormatsGray<'r, 'a, B, STEP, OFFSET>
{
    /// `pixel_formats_gray::base_shift`
    pub const BASE_SHIFT: u32 = Gray8::BASE_SHIFT;
    /// `pixel_formats_gray::base_size`
    pub const BASE_SIZE: u32 = Gray8::BASE_SIZE;
    /// `pixel_formats_gray::base_mask`
    pub const BASE_MASK: u32 = Gray8::BASE_MASK;

    /// `pixel_formats_gray::pixel_formats_gray`
    pub fn new(rb: &'r mut RenderingBuffer<'a>) -> Self {
        Self {
            rbuf: rb,
            blender: PhantomData,
        }
    }

    /// `(value_type*)m_rbuf->row(y) + x * Step + Offset`: where the gray byte
    /// of the pixel is in the buffer. The product and the sum are unsigned,
    /// so a negative x lands far behind the buffer, not before the row.
    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let offset = (x as u32)
            .wrapping_mul(STEP as u32)
            .wrapping_add(OFFSET as u32);
        self.rbuf.row_offset(y as u32)?.checked_add(offset as usize)
    }

    /// `m_rbuf->row(y) + x * Step * sizeof(value_type) + Offset *
    /// sizeof(value_type)`
    fn byte_index(&self, x: i32, y: i32) -> Option<usize> {
        let offset = ((x as u32).wrapping_mul(STEP as u32) as usize).checked_add(OFFSET)?;
        self.rbuf.row_offset(y as u32)?.checked_add(offset)
    }

    /// The gray bytes of the pixels from (x, y) on, `len` of them as a
    /// `do ... while(--len)` counts: none is 2^32. They end with the buffer.
    fn pixels_mut(&mut self, x: i32, y: i32, len: u32) -> impl Iterator<Item = &mut u8> {
        let count = if len == 0 { usize::MAX } else { len as usize };
        let start = self.index(x, y);
        let buf = self.rbuf.buf_mut();
        let tail = match start {
            Some(start) => buf.get_mut(start..).unwrap_or(&mut []),
            None => &mut [],
        };
        tail.iter_mut().step_by(STEP.max(1)).take(count)
    }

    /// `pixel_formats_gray::copy_or_blend_pix(value_type* p, const
    /// color_type& c, unsigned cover)`
    #[inline]
    fn copy_or_blend_pix_cover(p: &mut u8, c: &Gray8, cover: u32) {
        if c.a != 0 {
            let alpha = (u32::from(c.a) * (cover + 1)) >> 8;
            if alpha == Self::BASE_MASK {
                *p = c.v;
            } else {
                B::blend_pix(p, u32::from(c.v), alpha, cover);
            }
        }
    }

    /// `pixel_formats_gray::copy_or_blend_pix(value_type* p, const
    /// color_type& c)`, which nothing calls.
    #[inline]
    #[allow(dead_code)]
    fn copy_or_blend_pix(p: &mut u8, c: &Gray8) {
        if c.a != 0 {
            if u32::from(c.a) == Self::BASE_MASK {
                *p = c.v;
            } else {
                B::blend_pix(p, u32::from(c.v), u32::from(c.a), 0);
            }
        }
    }

    /// `pixel_formats_gray::width`
    #[inline]
    pub fn width(&self) -> u32 {
        self.rbuf.width()
    }

    /// `pixel_formats_gray::height`
    #[inline]
    pub fn height(&self) -> u32 {
        self.rbuf.height()
    }

    /// `pixel_formats_gray::pixel`; black outside the buffer.
    #[inline]
    pub fn pixel(&self, x: i32, y: i32) -> Gray8 {
        let v = self
            .index(x, y)
            .and_then(|i| self.rbuf.buf().get(i))
            .copied()
            .unwrap_or(0);
        Gray8::opaque(u32::from(v))
    }

    /// `pixel_formats_gray::row`
    pub fn row(&self, x: i32, y: i32) -> RowData<'_> {
        let ptr = self
            .byte_index(x, y)
            .and_then(|i| self.rbuf.buf().get(i..))
            .unwrap_or(&[]);
        RowData {
            x1: x,
            x2: self.width().wrapping_sub(1) as i32,
            ptr,
        }
    }

    /// `pixel_formats_gray::span`
    pub fn span(&mut self, x: i32, y: i32, len: u32) -> SpanData<'_> {
        let index = self.byte_index(x, y);
        let buf = self.rbuf.buf_mut();
        let ptr = match index {
            Some(i) => buf.get_mut(i..).unwrap_or(&mut []),
            None => &mut [],
        };
        SpanData { x, len, ptr }
    }

    /// `pixel_formats_gray::copy_pixel`
    #[inline]
    pub fn copy_pixel(&mut self, x: i32, y: i32, c: &Gray8) {
        if let Some(p) = self.pixels_mut(x, y, 1).next() {
            *p = c.v;
        }
    }

    /// `pixel_formats_gray::blend_pixel`
    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, c: &Gray8, cover: u8) {
        if let Some(p) = self.pixels_mut(x, y, 1).next() {
            Self::copy_or_blend_pix_cover(p, c, u32::from(cover));
        }
    }

    /// `pixel_formats_gray::copy_hline`
    #[inline]
    pub fn copy_hline(&mut self, x: i32, y: i32, len: u32, c: &Gray8) {
        for p in self.pixels_mut(x, y, len) {
            *p = c.v;
        }
    }

    /// `pixel_formats_gray::blend_hline`
    pub fn blend_hline(&mut self, x: i32, y: i32, len: u32, c: &Gray8, cover: u8) {
        if c.a != 0 {
            let alpha = (u32::from(c.a) * (u32::from(cover) + 1)) >> 8;
            if alpha == Self::BASE_MASK {
                for p in self.pixels_mut(x, y, len) {
                    *p = c.v;
                }
            } else {
                for p in self.pixels_mut(x, y, len) {
                    B::blend_pix(p, u32::from(c.v), alpha, u32::from(cover));
                }
            }
        }
    }

    /// `pixel_formats_gray::blend_solid_hspan`: `len` pixels, each with its
    /// own coverage. Where `covers` is shorter than `len` the original reads
    /// past it; this stops.
    pub fn blend_solid_hspan(&mut self, x: i32, y: i32, len: u32, c: &Gray8, covers: &[u8]) {
        if c.a != 0 {
            for (p, &cover) in self.pixels_mut(x, y, len).zip(covers) {
                let alpha = (u32::from(c.a) * (u32::from(cover) + 1)) >> 8;
                if alpha == Self::BASE_MASK {
                    *p = c.v;
                } else {
                    B::blend_pix(p, u32::from(c.v), alpha, u32::from(cover));
                }
            }
        }
    }
}

impl<B: Blender, const STEP: usize, const OFFSET: usize> PixelFormat
    for PixelFormatsGray<'_, '_, B, STEP, OFFSET>
{
    type ColorType = Gray8;

    fn width(&self) -> u32 {
        PixelFormatsGray::width(self)
    }

    fn height(&self) -> u32 {
        PixelFormatsGray::height(self)
    }

    fn blend_hline(&mut self, x: i32, y: i32, len: u32, c: &Gray8, cover: u8) {
        PixelFormatsGray::blend_hline(self, x, y, len, c, cover);
    }

    fn blend_solid_hspan(&mut self, x: i32, y: i32, len: u32, c: &Gray8, covers: &[u8]) {
        PixelFormatsGray::blend_solid_hspan(self, x, y, len, c, covers);
    }
}

/// `blender_gray8`
pub type BlenderGray8 = BlenderGray<Gray8>;
/// `pixfmt_gray8`
pub type PixfmtGray8<'r, 'a> = PixelFormatsGray<'r, 'a, BlenderGray8, 1, 0>;
