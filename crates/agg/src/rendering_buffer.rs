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
// Ported from PDFium: third_party/agg23/agg_rendering_buffer.h

/// `rendering_buffer::row_data`: a row of pixels to read, from the pixel
/// `x1` on.
#[derive(Debug, Clone, Copy)]
pub struct RowData<'a> {
    pub x1: i32,
    pub x2: i32,
    /// `ptr`: the bytes from the pixel `x1` to the end of the buffer.
    pub ptr: &'a [u8],
}

/// `rendering_buffer::span_data`: a span of pixels to write.
#[derive(Debug)]
pub struct SpanData<'a> {
    pub x: i32,
    pub len: u32,
    /// `ptr`: the bytes from the pixel `x` to the end of the buffer.
    pub ptr: &'a mut [u8],
}

/// `rendering_buffer`: a pixel buffer that belongs to someone else, seen as
/// rows. A negative stride makes the first row the last one of the buffer.
///
/// A row is a place in the buffer and, as a pointer in the original, is not
/// bounded by its width: what is written past the end of a row lands in the
/// rows that follow in memory. Past the buffer nothing is read or written.
#[derive(Debug)]
pub struct RenderingBuffer<'a> {
    buf: &'a mut [u8],
    width: u32,
    height: u32,
    stride: i32,
}

impl<'a> RenderingBuffer<'a> {
    /// `rendering_buffer::rendering_buffer(int8u* buf, unsigned width,
    /// unsigned height, int stride)`
    pub fn new(buf: &'a mut [u8], width: u32, height: u32, stride: i32) -> Self {
        Self {
            buf,
            width,
            height,
            stride,
        }
    }

    /// `rendering_buffer::attach`. The original fills a table of row
    /// pointers here, `m_rows`; `row_offset` computes its entries instead.
    pub fn attach(&mut self, buf: &'a mut [u8], width: u32, height: u32, stride: i32) {
        self.buf = buf;
        self.width = width;
        self.height = height;
        self.stride = stride;
    }

    /// `rendering_buffer::buf`
    pub fn buf(&self) -> &[u8] {
        self.buf
    }

    /// `rendering_buffer::buf`
    pub fn buf_mut(&mut self) -> &mut [u8] {
        self.buf
    }

    /// `rendering_buffer::width`
    pub fn width(&self) -> u32 {
        self.width
    }

    /// `rendering_buffer::height`
    pub fn height(&self) -> u32 {
        self.height
    }

    /// `rendering_buffer::stride`
    pub fn stride(&self) -> i32 {
        self.stride
    }

    /// `rendering_buffer::stride_abs`
    pub fn stride_abs(&self) -> u32 {
        self.stride.unsigned_abs()
    }

    /// `m_rows[y]`: where the row `y` starts in the buffer, or `None` for a
    /// row the buffer does not have.
    pub fn row_offset(&self, y: u32) -> Option<usize> {
        if y >= self.height {
            return None;
        }
        let stride = i64::from(self.stride);
        let mut row_ptr = 0i64;
        if self.stride < 0 {
            // row_ptr = m_buf - int(height - 1) * stride
            row_ptr = -i64::from(self.height.wrapping_sub(1) as i32) * stride;
        }
        let offset = row_ptr + i64::from(y) * stride;
        usize::try_from(offset).ok().filter(|&o| o < self.buf.len())
    }

    /// `rendering_buffer::row`: the buffer from the start of the row `y` on;
    /// empty for a row the buffer does not have.
    pub fn row(&self, y: u32) -> &[u8] {
        self.row_offset(y)
            .and_then(|o| self.buf.get(o..))
            .unwrap_or(&[])
    }

    /// `rendering_buffer::row`: the buffer from the start of the row `y` on;
    /// empty for a row the buffer does not have.
    pub fn row_mut(&mut self, y: u32) -> &mut [u8] {
        match self.row_offset(y) {
            Some(o) => self.buf.get_mut(o..).unwrap_or(&mut []),
            None => &mut [],
        }
    }

    /// `rendering_buffer::next_row`: the place one stride after `p`, both as
    /// offsets into the buffer.
    pub fn next_row(&self, p: usize) -> Option<usize> {
        let next = i64::try_from(p).ok()? + i64::from(self.stride);
        usize::try_from(next).ok().filter(|&o| o < self.buf.len())
    }

    /// `rendering_buffer::rows`: where each row starts in the buffer.
    pub fn rows(&self) -> impl Iterator<Item = Option<usize>> + '_ {
        (0..self.height).map(|y| self.row_offset(y))
    }
}
