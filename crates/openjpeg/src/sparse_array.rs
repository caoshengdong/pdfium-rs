// The copyright in this software is being made available under the 2-clauses
// BSD License, included below. This software may be subject to other third
// party and contributor rights, including patent rights, and no such rights
// are granted under this license.
//
// Copyright (c) 2017, IntoPix SA <contact@intopix.com>
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice, this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS `AS IS'
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED.  IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Ported from PDFium: third_party/libopenjpeg/src/sparse_array.c
// Ported from PDFium: third_party/libopenjpeg/src/sparse_array.h

//! A two-dimensional array of which only the blocks that were written are stored. Decoding a
//! part of a tile uses it.

use crate::intmath::{allocation_fits, uint_ceildiv};

/// `opj_sparse_array_int32_t`.
#[derive(Debug)]
pub(crate) struct SparseArray {
    width: u32,
    height: u32,
    block_width: u32,
    block_height: u32,
    block_count_hor: u32,
    data_blocks: Vec<Option<Box<[i32]>>>,
}

/// A rectangle of the array, without its right and bottom borders.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Region {
    pub(crate) x0: u32,
    pub(crate) y0: u32,
    pub(crate) x1: u32,
    pub(crate) y1: u32,
}

/// Where the samples of a region are in a buffer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Layout {
    /// The index of the first sample.
    pub(crate) offset: usize,
    /// The distance of two samples in a row.
    pub(crate) col_stride: usize,
    /// The distance of two rows.
    pub(crate) line_stride: usize,
}

/// The part of a region that is in one block.
struct Piece {
    block: usize,
    in_block: usize,
    in_buffer: usize,
    width: usize,
    height: usize,
}

impl SparseArray {
    /// `opj_sparse_array_int32_create`.
    pub(crate) fn new(
        width: u32,
        height: u32,
        block_width: u32,
        block_height: u32,
    ) -> Option<SparseArray> {
        if width == 0 || height == 0 || block_width == 0 || block_height == 0 {
            return None;
        }
        if block_width > u32::MAX / block_height / 4 {
            return None;
        }
        let block_count_hor = uint_ceildiv(width, block_width);
        let block_count_ver = uint_ceildiv(height, block_height);
        let count = block_count_hor.checked_mul(block_count_ver)?;
        // The C code allocates pointers.
        if !allocation_fits(u64::from(count) * 8) {
            return None;
        }
        Some(SparseArray {
            width,
            height,
            block_width,
            block_height,
            block_count_hor,
            data_blocks: vec![None; count as usize],
        })
    }

    /// `opj_sparse_array_is_region_valid`.
    pub(crate) fn is_region_valid(&self, r: Region) -> bool {
        !(r.x0 >= self.width
            || r.x1 <= r.x0
            || r.x1 > self.width
            || r.y0 >= self.height
            || r.y1 <= r.y0
            || r.y1 > self.height)
    }

    /// The walk over the blocks of `opj_sparse_array_int32_read_or_write`, for a valid region.
    fn pieces(&self, r: Region, layout: Layout) -> impl Iterator<Item = Piece> + use<> {
        let (bw, bh) = (self.block_width, self.block_height);
        let hor = self.block_count_hor;
        (r.y0 / bh..=(r.y1 - 1) / bh).flat_map(move |block_y| {
            // No product exceeds the size of the array.
            let y = r.y0.max(block_y * bh);
            let y_end = u64::from(r.y1).min(u64::from(block_y + 1) * u64::from(bh)) as u32;
            (r.x0 / bw..=(r.x1 - 1) / bw).map(move |block_x| {
                let x = r.x0.max(block_x * bw);
                let x_end = u64::from(r.x1).min(u64::from(block_x + 1) * u64::from(bw)) as u32;
                Piece {
                    block: (block_y * hor + block_x) as usize,
                    in_block: (y % bh) as usize * bw as usize + (x % bw) as usize,
                    in_buffer: layout.offset
                        + (y - r.y0) as usize * layout.line_stride
                        + (x - r.x0) as usize * layout.col_stride,
                    width: (x_end - x) as usize,
                    height: (y_end - y) as usize,
                }
            })
        })
    }

    /// `opj_sparse_array_int32_read` in the forgiving mode: leaves the buffer as it is when the
    /// region is not inside the array.
    pub(crate) fn read(&self, region: Region, dest: &mut [i32], layout: Layout) {
        if !self.is_region_valid(region) {
            return;
        }
        for piece in self.pieces(region, layout) {
            let block = self.data_blocks[piece.block].as_deref();
            for row in 0..piece.height {
                let to = piece.in_buffer + row * layout.line_stride;
                let from = piece.in_block + row * self.block_width as usize;
                for k in 0..piece.width {
                    dest[to + k * layout.col_stride] = block.map_or(0, |block| block[from + k]);
                }
            }
        }
    }

    /// `opj_sparse_array_int32_write` in the forgiving mode: does nothing when the region is
    /// not inside the array.
    pub(crate) fn write(&mut self, region: Region, src: &[i32], layout: Layout) {
        if !self.is_region_valid(region) {
            return;
        }
        let block_size = self.block_width as usize * self.block_height as usize;
        for piece in self.pieces(region, layout) {
            let block = self.data_blocks[piece.block]
                .get_or_insert_with(|| vec![0; block_size].into_boxed_slice());
            for row in 0..piece.height {
                let from = piece.in_buffer + row * layout.line_stride;
                let to = piece.in_block + row * self.block_width as usize;
                for k in 0..piece.width {
                    block[to + k] = src[from + k * layout.col_stride];
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_what_was_written() {
        let mut array = SparseArray::new(10, 7, 4, 3).unwrap();
        let region = Region {
            x0: 3,
            y0: 2,
            x1: 9,
            y1: 7,
        };
        let src: Vec<i32> = (1..=30).collect();
        array.write(
            region,
            &src,
            Layout {
                offset: 0,
                col_stride: 1,
                line_stride: 6,
            },
        );
        let mut dest = vec![-1; 60];
        array.read(
            region,
            &mut dest,
            Layout {
                offset: 1,
                col_stride: 2,
                line_stride: 12,
            },
        );
        for (i, value) in src.iter().enumerate() {
            assert_eq!(dest[2 * i + 1], *value);
            assert_eq!(dest[2 * i], -1);
        }
        let mut corner = [7];
        let first = Region {
            x0: 0,
            y0: 0,
            x1: 1,
            y1: 1,
        };
        array.read(
            first,
            &mut corner,
            Layout {
                offset: 0,
                col_stride: 1,
                line_stride: 1,
            },
        );
        assert_eq!(corner, [0]);
        let outside = Region {
            x0: 0,
            y0: 0,
            x1: 11,
            y1: 1,
        };
        corner = [7];
        array.read(
            outside,
            &mut corner,
            Layout {
                offset: 0,
                col_stride: 1,
                line_stride: 1,
            },
        );
        assert_eq!(corner, [7]);
    }
}
