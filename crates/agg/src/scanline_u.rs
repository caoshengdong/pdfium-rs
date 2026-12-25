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
// Ported from PDFium: third_party/agg23/agg_scanline_u.h

use crate::rasterizer_scanline_aa::Scanline;

/// What `scanline_u` is instantiated with, its `CoverT`: `int8u` for
/// `scanline_u8`.
pub trait Cover: Copy + Default {
    /// `(cover_type)cover`: the cast from the `unsigned` the rasterizer
    /// gives.
    fn from_u32(cover: u32) -> Self;
}

impl Cover for u8 {
    fn from_u32(cover: u32) -> Self {
        cover as u8
    }
}

/// `scanline_u::span`: a run of pixels with a coverage each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Span {
    /// The x of the first pixel. `coord_type` is `int16`: larger values wrap.
    pub x: i16,
    /// The number of pixels. `coord_type` is `int16`: longer runs wrap.
    pub len: i16,
    /// `covers`: where the coverage of the first pixel is. The original has
    /// a pointer into the covers of the scanline; this is the index there,
    /// to be handed to `ScanlineU::covers`.
    pub covers: usize,
}

/// `scanline_u`: the unpacked scanline container, with one coverage value
/// for each pixel of each span.
#[derive(Debug, Clone)]
pub struct ScanlineU<CoverT = u8> {
    min_x: i32,
    max_len: u32,
    last_x: i32,
    y: i32,
    covers: Vec<CoverT>,
    /// `m_spans`. The first element is never a span: `m_cur_span` starts
    /// there and is moved on before a span is written.
    spans: Vec<Span>,
    /// `m_cur_span`, as an index into `m_spans`.
    cur_span: usize,
}

impl<CoverT: Cover> Default for ScanlineU<CoverT> {
    fn default() -> Self {
        Self::new()
    }
}

impl<CoverT: Cover> ScanlineU<CoverT> {
    /// `scanline_u::scanline_u`
    pub const fn new() -> Self {
        Self {
            min_x: 0,
            max_len: 0,
            last_x: 0x7FFF_FFF0,
            // Not initialized by the original.
            y: 0,
            covers: Vec::new(),
            spans: Vec::new(),
            cur_span: 0,
        }
    }

    /// `scanline_u::reset`: makes room for the pixels `min_x..=max_x`.
    pub fn reset(&mut self, min_x: i32, max_x: i32) {
        let max_len = max_x.wrapping_sub(min_x).wrapping_add(2) as u32;
        if max_len > self.max_len {
            self.covers = vec![CoverT::default(); max_len as usize];
            self.spans = vec![Span::default(); max_len as usize];
            self.max_len = max_len;
        }
        self.last_x = 0x7FFF_FFF0;
        self.min_x = min_x;
        self.cur_span = 0;
    }

    /// Starts a span at the index `x` of the covers, or makes the current
    /// one `len` longer when it ends just before.
    fn extend_span(&mut self, x: i32, len: i16) {
        if x == self.last_x.wrapping_add(1) {
            if let Some(span) = self.spans.get_mut(self.cur_span) {
                span.len = span.len.wrapping_add(len);
            }
        } else {
            self.cur_span += 1;
            if let Some(span) = self.spans.get_mut(self.cur_span) {
                span.x = x.wrapping_add(self.min_x) as i16;
                span.len = len;
                span.covers = x as usize;
            }
        }
    }

    /// `scanline_u::add_cell`
    pub fn add_cell(&mut self, x: i32, cover: u32) {
        let x = x.wrapping_sub(self.min_x);
        if let Some(c) = self.covers.get_mut(x as usize) {
            *c = CoverT::from_u32(cover);
        }
        self.extend_span(x, 1);
        self.last_x = x;
    }

    /// `scanline_u::add_cells`
    pub fn add_cells(&mut self, x: i32, len: u32, covers: &[CoverT]) {
        let x = x.wrapping_sub(self.min_x);
        let start = x as usize;
        let n = (len as usize).min(covers.len());
        if let Some(dst) = self.covers.get_mut(start..start.saturating_add(n)) {
            dst.copy_from_slice(&covers[..n]);
        }
        self.extend_span(x, len as i16);
        self.last_x = x.wrapping_add(len as i32).wrapping_sub(1);
    }

    /// `scanline_u::add_span`
    pub fn add_span(&mut self, x: i32, len: u32, cover: u32) {
        let x = x.wrapping_sub(self.min_x);
        let start = x as usize;
        if let Some(dst) = self
            .covers
            .get_mut(start..start.saturating_add(len as usize))
        {
            dst.fill(CoverT::from_u32(cover));
        }
        self.extend_span(x, len as i16);
        self.last_x = x.wrapping_add(len as i32).wrapping_sub(1);
    }

    /// `scanline_u::finalize`
    pub fn finalize(&mut self, y: i32) {
        self.y = y;
    }

    /// `scanline_u::reset_spans`
    pub fn reset_spans(&mut self) {
        self.last_x = 0x7FFF_FFF0;
        self.cur_span = 0;
    }

    /// `scanline_u::y`
    pub fn y(&self) -> i32 {
        self.y
    }

    /// `scanline_u::num_spans`
    pub fn num_spans(&self) -> u32 {
        self.cur_span as u32
    }

    /// `scanline_u::begin`: the spans of the scanline, `num_spans()` of them,
    /// from left to right.
    pub fn begin(&self) -> &[Span] {
        self.spans.get(1..=self.cur_span).unwrap_or(&[])
    }

    /// `span->covers`: the coverage of the pixels of a span, starting with
    /// its first. As the pointer of the original, it does not end with the
    /// span; take `span.len` of it.
    pub fn covers(&self, span: &Span) -> &[CoverT] {
        self.covers.get(span.covers..).unwrap_or(&[])
    }
}

impl<CoverT: Cover> Scanline for ScanlineU<CoverT> {
    fn reset(&mut self, min_x: i32, max_x: i32) {
        ScanlineU::reset(self, min_x, max_x);
    }

    fn reset_spans(&mut self) {
        ScanlineU::reset_spans(self);
    }

    fn add_cell(&mut self, x: i32, cover: u32) {
        ScanlineU::add_cell(self, x, cover);
    }

    fn add_span(&mut self, x: i32, len: u32, cover: u32) {
        ScanlineU::add_span(self, x, len, cover);
    }

    fn finalize(&mut self, y: i32) {
        ScanlineU::finalize(self, y);
    }

    fn num_spans(&self) -> u32 {
        ScanlineU::num_spans(self)
    }
}

/// `scanline_u8`
pub type ScanlineU8 = ScanlineU<u8>;
