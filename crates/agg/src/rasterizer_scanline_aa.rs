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
// Ported from PDFium: third_party/agg23/agg_rasterizer_scanline_aa.h,
// agg_rasterizer_scanline_aa.cpp

use crate::array::PodArray;
use crate::basics::{Rect, VertexSource, is_close, is_move_to, is_stop, is_vertex};
use crate::clip_liang_barsky::{clip_liang_barsky, clipping_flags};

/// `poly_base_shift`
pub const POLY_BASE_SHIFT: i32 = 8;
/// `poly_base_size`
pub const POLY_BASE_SIZE: i32 = 1 << POLY_BASE_SHIFT;
/// `poly_base_mask`
pub const POLY_BASE_MASK: i32 = POLY_BASE_SIZE - 1;

/// `poly_coord`: a coordinate in 24.8 fixed point. Values out of range
/// saturate and NaN is 0, as with `pdfium::saturated_cast<int>`.
#[inline]
pub fn poly_coord(c: f32) -> i32 {
    (c * POLY_BASE_SIZE as f32) as i32
}

/// `cell_aa`: what the outline covers of one pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CellAa {
    pub x: i32,
    pub y: i32,
    pub cover: i32,
    pub area: i32,
}

impl CellAa {
    /// `cell_aa::set`
    #[inline]
    pub fn set(&mut self, x: i32, y: i32, c: i32, a: i32) {
        self.x = x;
        self.y = y;
        self.cover = c;
        self.area = a;
    }

    /// `cell_aa::set_coord`
    #[inline]
    pub fn set_coord(&mut self, x: i32, y: i32) {
        self.x = x;
        self.y = y;
    }

    /// `cell_aa::set_cover`
    #[inline]
    pub fn set_cover(&mut self, c: i32, a: i32) {
        self.cover = c;
        self.area = a;
    }

    /// `cell_aa::add_cover`. The sums wrap where the original overflows.
    #[inline]
    pub fn add_cover(&mut self, c: i32, a: i32) {
        self.cover = self.cover.wrapping_add(c);
        self.area = self.area.wrapping_add(a);
    }
}

/// `outline_aa::cell_block_shift`
const CELL_BLOCK_SHIFT: u32 = 12;
/// `outline_aa::cell_block_size`
const CELL_BLOCK_SIZE: u32 = 1 << CELL_BLOCK_SHIFT;
/// `outline_aa::cell_block_mask`
const CELL_BLOCK_MASK: u32 = CELL_BLOCK_SIZE - 1;
/// `outline_aa::cell_block_limit`
const CELL_BLOCK_LIMIT: u32 = 1024;

/// `outline_aa::sorted_y`: where the cells of one scanline are in the sorted
/// cells.
#[derive(Debug, Clone, Copy, Default)]
struct SortedY {
    start: u32,
    num: u32,
}

/// `outline_aa`: turns the lines of an outline into cells and sorts them by
/// scanline and x.
#[derive(Debug)]
pub struct OutlineAa {
    /// `m_num_blocks`: how many blocks of 4096 cells were ever allocated.
    /// It is kept by `reset`, and no cell is taken once it has reached
    /// `cell_block_limit` and a new block would be started.
    num_blocks: u32,
    cur_block: u32,
    /// `m_cells`, the blocks one after the other; its length is
    /// `m_num_cells`.
    cells: Vec<CellAa>,
    /// `m_sorted_cells`: indices into `cells` where the original has
    /// pointers.
    sorted_cells: PodArray<u32>,
    sorted_y: PodArray<SortedY>,
    cur_cell: CellAa,
    cur_x: i32,
    cur_y: i32,
    min_x: i32,
    min_y: i32,
    max_x: i32,
    max_y: i32,
    sorted: bool,
}

impl Default for OutlineAa {
    fn default() -> Self {
        Self::new()
    }
}

impl OutlineAa {
    /// `outline_aa::outline_aa`
    pub const fn new() -> Self {
        Self {
            num_blocks: 0,
            cur_block: 0,
            cells: Vec::new(),
            sorted_cells: PodArray::new(),
            sorted_y: PodArray::new(),
            cur_cell: CellAa {
                x: 0x7FFF_FFFF,
                y: 0x7FFF_FFFF,
                cover: 0,
                area: 0,
            },
            cur_x: 0,
            cur_y: 0,
            min_x: 0x7FFF_FFFF,
            min_y: 0x7FFF_FFFF,
            max_x: -0x7FFF_FFFF,
            max_y: -0x7FFF_FFFF,
            sorted: false,
        }
    }

    /// `outline_aa::reset`
    pub fn reset(&mut self) {
        self.cells.clear();
        self.cur_block = 0;
        self.cur_cell.set(0x7FFF_FFFF, 0x7FFF_FFFF, 0, 0);
        self.sorted = false;
        self.min_x = 0x7FFF_FFFF;
        self.min_y = 0x7FFF_FFFF;
        self.max_x = -0x7FFF_FFFF;
        self.max_y = -0x7FFF_FFFF;
    }

    /// `outline_aa::move_to`
    pub fn move_to(&mut self, x: i32, y: i32) {
        if self.sorted {
            self.reset();
        }
        self.set_cur_cell(x >> POLY_BASE_SHIFT, y >> POLY_BASE_SHIFT);
        self.cur_x = x;
        self.cur_y = y;
    }

    /// `outline_aa::line_to`
    pub fn line_to(&mut self, x: i32, y: i32) {
        self.render_line(self.cur_x, self.cur_y, x, y);
        self.cur_x = x;
        self.cur_y = y;
        self.sorted = false;
    }

    /// `outline_aa::min_x`
    pub fn min_x(&self) -> i32 {
        self.min_x
    }

    /// `outline_aa::min_y`
    pub fn min_y(&self) -> i32 {
        self.min_y
    }

    /// `outline_aa::max_x`
    pub fn max_x(&self) -> i32 {
        self.max_x
    }

    /// `outline_aa::max_y`
    pub fn max_y(&self) -> i32 {
        self.max_y
    }

    /// `outline_aa::total_cells`
    pub fn total_cells(&self) -> u32 {
        self.cells.len() as u32
    }

    /// `outline_aa::scanline_num_cells`
    pub fn scanline_num_cells(&self, y: u32) -> u32 {
        self.sorted_y
            .get(y.wrapping_sub(self.min_y as u32))
            .map_or(0, |sy| sy.num)
    }

    /// `outline_aa::scanline_cells`: the cells of the scanline `y` from left
    /// to right, as indices for `cell`. They are `scanline_num_cells(y)`.
    pub fn scanline_cells(&self, y: u32) -> &[u32] {
        let Some(sy) = self.sorted_y.get(y.wrapping_sub(self.min_y as u32)) else {
            return &[];
        };
        let start = sy.start as usize;
        self.sorted_cells
            .data()
            .get(start..start.saturating_add(sy.num as usize))
            .unwrap_or(&[])
    }

    /// The cell an index of `scanline_cells` stands for.
    pub fn cell(&self, index: u32) -> CellAa {
        self.cells.get(index as usize).copied().unwrap_or_default()
    }

    /// `outline_aa::sorted`
    pub fn sorted(&self) -> bool {
        self.sorted
    }

    /// `outline_aa::allocate_block`
    fn allocate_block(&mut self) {
        if self.cur_block >= self.num_blocks {
            self.num_blocks += 1;
            self.cells.reserve(CELL_BLOCK_SIZE as usize);
        }
        self.cur_block += 1;
    }

    /// `outline_aa::add_cur_cell`
    #[inline]
    fn add_cur_cell(&mut self) {
        if (self.cur_cell.area | self.cur_cell.cover) != 0 {
            if (self.total_cells() & CELL_BLOCK_MASK) == 0 {
                if self.num_blocks >= CELL_BLOCK_LIMIT {
                    return;
                }
                self.allocate_block();
            }
            self.cells.push(self.cur_cell);
        }
    }

    /// `outline_aa::set_cur_cell`
    #[inline]
    fn set_cur_cell(&mut self, x: i32, y: i32) {
        if self.cur_cell.x != x || self.cur_cell.y != y {
            self.add_cur_cell();
            self.cur_cell.set(x, y, 0, 0);
            if x < self.min_x {
                self.min_x = x;
            }
            if x > self.max_x {
                self.max_x = x;
            }
            if y < self.min_y {
                self.min_y = y;
            }
            if y > self.max_y {
                self.max_y = y;
            }
        }
    }

    /// `outline_aa::render_hline`: the part of a line within the scanline
    /// `ey`; `y1` and `y2` are within 0..=256 of it.
    #[inline]
    fn render_hline(&mut self, ey: i32, x1: i32, y1: i32, x2: i32, y2: i32) {
        let mut y1 = y1;
        let mut ex1 = x1 >> POLY_BASE_SHIFT;
        let ex2 = x2 >> POLY_BASE_SHIFT;
        let fx1 = x1 & POLY_BASE_MASK;
        let fx2 = x2 & POLY_BASE_MASK;
        if y1 == y2 {
            self.set_cur_cell(ex2, ey);
            return;
        }
        if ex1 == ex2 {
            let delta = y2.wrapping_sub(y1);
            self.cur_cell
                .add_cover(delta, (fx1 + fx2).wrapping_mul(delta));
            return;
        }
        let mut p = (POLY_BASE_SIZE - fx1).wrapping_mul(y2.wrapping_sub(y1));
        let mut first = POLY_BASE_SIZE;
        let mut incr = 1;
        // pdfium::CheckSub(x2, x1)
        let Some(mut dx) = x2.checked_sub(x1) else {
            return;
        };
        if dx < 0 {
            p = fx1.wrapping_mul(y2.wrapping_sub(y1));
            first = 0;
            incr = -1;
            let Some(neg) = dx.checked_neg() else {
                return;
            };
            dx = neg;
        }
        // Not zero: the two ends are in different cells.
        let positive_dx = dx;
        let mut delta = p.wrapping_div(positive_dx);
        let mut modulo = p.wrapping_rem(positive_dx);
        if modulo < 0 {
            delta -= 1;
            modulo += positive_dx;
        }
        self.cur_cell
            .add_cover(delta, (fx1 + first).wrapping_mul(delta));
        ex1 += incr;
        self.set_cur_cell(ex1, ey);
        y1 = y1.wrapping_add(delta);
        if ex1 != ex2 {
            p = POLY_BASE_SIZE.wrapping_mul(y2.wrapping_sub(y1).wrapping_add(delta));
            let mut lift = p.wrapping_div(positive_dx);
            let mut rem = p.wrapping_rem(positive_dx);
            if rem < 0 {
                lift -= 1;
                rem += positive_dx;
            }
            modulo = modulo.wrapping_sub(positive_dx);
            while ex1 != ex2 {
                delta = lift;
                modulo = modulo.wrapping_add(rem);
                if modulo >= 0 {
                    modulo = modulo.wrapping_sub(positive_dx);
                    delta += 1;
                }
                self.cur_cell
                    .add_cover(delta, POLY_BASE_SIZE.wrapping_mul(delta));
                y1 = y1.wrapping_add(delta);
                ex1 += incr;
                self.set_cur_cell(ex1, ey);
            }
        }
        delta = y2.wrapping_sub(y1);
        self.cur_cell
            .add_cover(delta, (fx2 + POLY_BASE_SIZE - first).wrapping_mul(delta));
    }

    /// `outline_aa::render_line`
    fn render_line(&mut self, x1: i32, y1: i32, x2: i32, y2: i32) {
        // dx_limit
        const DX_LIMIT: i32 = 16384 << POLY_BASE_SHIFT;
        let Some(dx) = x2.checked_sub(x1) else {
            return;
        };
        if dx >= DX_LIMIT || dx <= -DX_LIMIT {
            let Some(cx) = x1.checked_add(x2).map(|v| v / 2) else {
                return;
            };
            let Some(cy) = y1.checked_add(y2).map(|v| v / 2) else {
                return;
            };
            self.render_line(x1, y1, cx, cy);
            self.render_line(cx, cy, x2, y2);
            // As in AGG 2.3, there is no return here: the whole line is
            // rendered once more below.
        }
        let Some(mut dy) = y2.checked_sub(y1) else {
            return;
        };

        let mut ey1 = y1 >> POLY_BASE_SHIFT;
        let ey2 = y2 >> POLY_BASE_SHIFT;
        let fy1 = y1 & POLY_BASE_MASK;
        let fy2 = y2 & POLY_BASE_MASK;
        if ey1 == ey2 {
            self.render_hline(ey1, x1, fy1, x2, fy2);
            return;
        }
        let mut incr = 1;
        if dx == 0 {
            let ex = x1 >> POLY_BASE_SHIFT;
            let two_fx = (x1 - (ex << POLY_BASE_SHIFT)) << 1;
            let mut first = POLY_BASE_SIZE;
            if dy < 0 {
                first = 0;
                incr = -1;
            }
            let mut delta = first - fy1;
            self.cur_cell.add_cover(delta, two_fx * delta);
            ey1 += incr;
            self.set_cur_cell(ex, ey1);
            delta = first + first - POLY_BASE_SIZE;
            let area = two_fx * delta;
            while ey1 != ey2 {
                self.cur_cell.set_cover(delta, area);
                ey1 += incr;
                self.set_cur_cell(ex, ey1);
            }
            delta = fy2 - POLY_BASE_SIZE + first;
            self.cur_cell.add_cover(delta, two_fx * delta);
            return;
        }
        let Some(mut p) = (POLY_BASE_SIZE - fy1).checked_mul(dx) else {
            return;
        };
        let mut first = POLY_BASE_SIZE;
        if dy < 0 {
            let Some(neg_p) = fy1.checked_mul(dx) else {
                return;
            };
            p = neg_p;
            first = 0;
            incr = -1;
            let Some(neg_dy) = dy.checked_neg() else {
                return;
            };
            dy = neg_dy;
        }
        // Not zero: the two ends are on different scanlines.
        let positive_dy = dy;
        let mut delta = p.wrapping_div(positive_dy);
        let mut modulo = p.wrapping_rem(positive_dy);
        if modulo < 0 {
            delta -= 1;
            modulo += positive_dy;
        }
        let mut x_from = x1.wrapping_add(delta);
        self.render_hline(ey1, x1, fy1, x_from, first);
        ey1 += incr;
        self.set_cur_cell(x_from >> POLY_BASE_SHIFT, ey1);
        if ey1 != ey2 {
            let Some(p) = POLY_BASE_SIZE.checked_mul(dx) else {
                return;
            };
            let mut lift = p.wrapping_div(positive_dy);
            let mut rem = p.wrapping_rem(positive_dy);
            if rem < 0 {
                lift -= 1;
                rem += positive_dy;
            }
            modulo = modulo.wrapping_sub(positive_dy);
            while ey1 != ey2 {
                delta = lift;
                modulo = modulo.wrapping_add(rem);
                if modulo >= 0 {
                    modulo = modulo.wrapping_sub(positive_dy);
                    delta += 1;
                }
                let x_to = x_from.wrapping_add(delta);
                self.render_hline(ey1, x_from, POLY_BASE_SIZE - first, x_to, first);
                x_from = x_to;
                ey1 += incr;
                self.set_cur_cell(x_from >> POLY_BASE_SHIFT, ey1);
            }
        }
        self.render_hline(ey1, x_from, POLY_BASE_SIZE - first, x2, fy2);
    }

    /// `outline_aa::sort_cells`
    pub fn sort_cells(&mut self) {
        if self.sorted {
            return;
        }
        self.add_cur_cell();
        let num_cells = self.total_cells();
        if num_cells == 0 {
            return;
        }
        self.sorted_cells.allocate(num_cells, 16);
        if self.max_y > 0 && self.min_y < 0 && self.min_y.wrapping_neg() > i32::MAX - self.max_y {
            return;
        }
        let size = self.max_y.wrapping_sub(self.min_y) as u32;
        let Some(size) = size.checked_add(1) else {
            return;
        };
        self.sorted_y.allocate(size, 16);
        self.sorted_y.zero();

        let min_y = self.min_y;
        let sorted_y = self.sorted_y.data_mut();
        let sorted_y = sorted_y.get_mut(..size as usize).unwrap_or(&mut []);
        // A cell is always within min_y..=max_y, so the lookups below find
        // their scanline.
        for cell in &self.cells {
            if let Some(sy) = sorted_y.get_mut(cell.y.wrapping_sub(min_y) as u32 as usize) {
                sy.start += 1;
            }
        }
        let mut start = 0u32;
        for sy in sorted_y.iter_mut() {
            let v = sy.start;
            sy.start = start;
            start += v;
        }
        let sorted_cells = self.sorted_cells.data_mut();
        for (i, cell) in self.cells.iter().enumerate() {
            if let Some(cur_y) = sorted_y.get_mut(cell.y.wrapping_sub(min_y) as u32 as usize) {
                if let Some(slot) = sorted_cells.get_mut((cur_y.start + cur_y.num) as usize) {
                    *slot = i as u32;
                }
                cur_y.num += 1;
            }
        }
        for cur_y in sorted_y.iter() {
            if cur_y.num != 0 {
                let start = cur_y.start as usize;
                if let Some(run) = sorted_cells.get_mut(start..start + cur_y.num as usize) {
                    qsort_cells(run, &self.cells);
                }
            }
        }
        self.sorted = true;
    }
}

/// `qsort_threshold`
const QSORT_THRESHOLD: usize = 9;

/// `qsort_cells`: sorts the cells of one scanline by x. `start` holds
/// indices into `cells` where the original has pointers; the order of cells
/// with the same x is that of the original.
fn qsort_cells(start: &mut [u32], cells: &[CellAa]) {
    #[inline]
    fn x_at(start: &[u32], cells: &[CellAa], i: usize) -> i32 {
        cells[start[i] as usize].x
    }

    let mut stack = [0usize; 80];
    let mut top = 0usize;
    let mut limit = start.len();
    let mut base = 0usize;
    loop {
        let len = limit - base;
        if len > QSORT_THRESHOLD {
            // we use base + len/2 as the pivot
            let pivot = base + len / 2;
            start.swap(base, pivot);
            let mut i = base + 1;
            let mut j = limit - 1;
            // now ensure that *i <= *base <= *j
            if x_at(start, cells, j) < x_at(start, cells, i) {
                start.swap(i, j);
            }
            if x_at(start, cells, base) < x_at(start, cells, i) {
                start.swap(base, i);
            }
            if x_at(start, cells, j) < x_at(start, cells, base) {
                start.swap(base, j);
            }
            loop {
                let x = x_at(start, cells, base);
                loop {
                    i += 1;
                    if x_at(start, cells, i) >= x {
                        break;
                    }
                }
                loop {
                    j -= 1;
                    if x >= x_at(start, cells, j) {
                        break;
                    }
                }
                if i > j {
                    break;
                }
                start.swap(i, j);
            }
            start.swap(base, j);
            // now, push the largest sub-array
            if j - base > limit - i {
                stack[top] = base;
                stack[top + 1] = j;
                base = i;
            } else {
                stack[top] = i;
                stack[top + 1] = limit;
                limit = j;
            }
            top += 2;
        } else {
            // the sub-array is small, perform insertion sort
            let mut j = base;
            let mut i = j + 1;
            while i < limit {
                while x_at(start, cells, j + 1) < x_at(start, cells, j) {
                    start.swap(j + 1, j);
                    if j == base {
                        break;
                    }
                    j -= 1;
                }
                j = i;
                i += 1;
            }
            if top > 0 {
                top -= 2;
                base = stack[top];
                limit = stack[top + 1];
            } else {
                break;
            }
        }
    }
}

/// The `Scanline` concept of `sweep_scanline` and `render_scanlines`: what
/// the rasterizer writes the coverage of one scanline to. `scanline_u` and
/// `scanline_hit_test` are scanlines.
pub trait Scanline {
    /// `reset`: called by `render_scanlines` with the horizontal extent of
    /// what is going to be swept. `scanline_hit_test` has none.
    fn reset(&mut self, _min_x: i32, _max_x: i32) {}
    /// `reset_spans`
    fn reset_spans(&mut self);
    /// `add_cell`
    fn add_cell(&mut self, x: i32, cover: u32);
    /// `add_span`
    fn add_span(&mut self, x: i32, len: u32, cover: u32);
    /// `finalize`
    fn finalize(&mut self, y: i32);
    /// `num_spans`
    fn num_spans(&self) -> u32;
}

/// `scanline_hit_test`: a scanline that only notes whether the pixel at one
/// x is covered.
#[derive(Debug, Clone)]
pub struct ScanlineHitTest {
    x: i32,
    hit: bool,
}

impl ScanlineHitTest {
    /// `scanline_hit_test::scanline_hit_test`
    pub const fn new(x: i32) -> Self {
        Self { x, hit: false }
    }

    /// `scanline_hit_test::hit`
    pub fn hit(&self) -> bool {
        self.hit
    }
}

impl Scanline for ScanlineHitTest {
    /// `scanline_hit_test::reset_spans`
    fn reset_spans(&mut self) {}

    /// `scanline_hit_test::finalize`
    fn finalize(&mut self, _y: i32) {}

    /// `scanline_hit_test::add_cell`
    fn add_cell(&mut self, x: i32, _cover: u32) {
        if self.x == x {
            self.hit = true;
        }
    }

    /// `scanline_hit_test::add_span`
    fn add_span(&mut self, x: i32, len: u32, _cover: u32) {
        if self.x >= x && self.x < x.wrapping_add(len as i32) {
            self.hit = true;
        }
    }

    /// `scanline_hit_test::num_spans`
    fn num_spans(&self) -> u32 {
        1
    }
}

/// `filling_rule_e`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FillingRule {
    /// `fill_non_zero`
    #[default]
    NonZero,
    /// `fill_even_odd`
    EvenOdd,
}

/// `rasterizer_scanline_aa::status`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Initial,
    LineTo,
    Closed,
}

/// `rasterizer_scanline_aa`: takes the vertices of filled polygons and gives
/// back, scanline by scanline, how much of each pixel they cover.
///
/// PDFium's copy has no gamma: `calculate_alpha` gives the coverage as it is.
#[derive(Debug)]
pub struct RasterizerScanlineAa {
    outline: OutlineAa,
    filling_rule: FillingRule,
    clipped_start_x: i32,
    clipped_start_y: i32,
    start_x: i32,
    start_y: i32,
    prev_x: i32,
    prev_y: i32,
    prev_flags: u32,
    status: Status,
    clip_box: Rect,
    clipping: bool,
    cur_y: i32,
}

impl Default for RasterizerScanlineAa {
    fn default() -> Self {
        Self::new()
    }
}

impl RasterizerScanlineAa {
    /// `rasterizer_scanline_aa::aa_num`
    pub const AA_NUM: i32 = 1 << 8;
    /// `rasterizer_scanline_aa::aa_mask`
    pub const AA_MASK: i32 = Self::AA_NUM - 1;
    /// `rasterizer_scanline_aa::aa_2num`
    pub const AA_2NUM: i32 = Self::AA_NUM * 2;
    /// `rasterizer_scanline_aa::aa_2mask`
    pub const AA_2MASK: i32 = Self::AA_2NUM - 1;

    /// `rasterizer_scanline_aa::rasterizer_scanline_aa`
    pub const fn new() -> Self {
        Self {
            outline: OutlineAa::new(),
            filling_rule: FillingRule::NonZero,
            clipped_start_x: 0,
            clipped_start_y: 0,
            // The original initializes none of the members from here to
            // `m_cur_y`, except `m_status` and `m_clipping`.
            start_x: 0,
            start_y: 0,
            prev_x: 0,
            prev_y: 0,
            prev_flags: 0,
            status: Status::Initial,
            clip_box: Rect::new(0, 0, 0, 0),
            clipping: false,
            cur_y: 0,
        }
    }

    /// `rasterizer_scanline_aa::filling_rule`: sets the filling rule.
    pub fn filling_rule(&mut self, filling_rule: FillingRule) {
        self.filling_rule = filling_rule;
    }

    /// `rasterizer_scanline_aa::min_x`
    pub fn min_x(&self) -> i32 {
        self.outline.min_x()
    }

    /// `rasterizer_scanline_aa::min_y`
    pub fn min_y(&self) -> i32 {
        self.outline.min_y()
    }

    /// `rasterizer_scanline_aa::max_x`
    pub fn max_x(&self) -> i32 {
        self.outline.max_x()
    }

    /// `rasterizer_scanline_aa::max_y`
    pub fn max_y(&self) -> i32 {
        self.outline.max_y()
    }

    /// The `outline_aa` of the rasterizer, `m_outline`, to look at its cells.
    pub fn outline(&self) -> &OutlineAa {
        &self.outline
    }

    /// `rasterizer_scanline_aa::reset`
    pub fn reset(&mut self) {
        self.outline.reset();
        self.status = Status::Initial;
    }

    /// `rasterizer_scanline_aa::clip_box`: sets the clip box, in pixels, and
    /// turns clipping on.
    pub fn clip_box(&mut self, x1: f32, y1: f32, x2: f32, y2: f32) {
        self.clip_box = Rect::new(
            poly_coord(x1),
            poly_coord(y1),
            poly_coord(x2),
            poly_coord(y2),
        );
        self.clip_box.normalize();
        self.clipping = true;
    }

    /// `rasterizer_scanline_aa::add_vertex`
    pub fn add_vertex(&mut self, x: f32, y: f32, cmd: u32) {
        if is_close(cmd) {
            self.close_polygon();
        } else if is_move_to(cmd) {
            self.move_to(poly_coord(x), poly_coord(y));
        } else if is_vertex(cmd) {
            self.line_to(poly_coord(x), poly_coord(y));
        }
    }

    /// `rasterizer_scanline_aa::move_to`, in 24.8 fixed point.
    pub fn move_to(&mut self, x: i32, y: i32) {
        if self.clipping {
            if self.outline.sorted() {
                self.reset();
            }
            if self.status == Status::LineTo {
                self.close_polygon();
            }
            self.prev_x = x;
            self.start_x = x;
            self.prev_y = y;
            self.start_y = y;
            self.status = Status::Initial;
            self.prev_flags = clipping_flags(x, y, &self.clip_box);
            if self.prev_flags == 0 {
                self.move_to_no_clip(x, y);
            }
        } else {
            self.move_to_no_clip(x, y);
        }
    }

    /// `rasterizer_scanline_aa::line_to`, in 24.8 fixed point.
    pub fn line_to(&mut self, x: i32, y: i32) {
        if self.clipping {
            self.clip_segment(x, y);
        } else {
            self.line_to_no_clip(x, y);
        }
    }

    /// `rasterizer_scanline_aa::close_polygon`
    pub fn close_polygon(&mut self) {
        if self.status != Status::LineTo {
            return;
        }
        if self.clipping {
            self.clip_segment(self.start_x, self.start_y);
        }
        self.close_polygon_no_clip();
    }

    /// `rasterizer_scanline_aa::calculate_alpha`: the coverage, 0 to 255, of
    /// a pixel from its accumulated area.
    #[inline]
    pub fn calculate_alpha(&self, area: i32, no_smooth: bool) -> u32 {
        let mut cover = area >> (POLY_BASE_SHIFT * 2 + 1 - 8);
        if cover < 0 {
            cover = cover.wrapping_neg();
        }
        if self.filling_rule == FillingRule::EvenOdd {
            cover &= Self::AA_2MASK;
            if cover > Self::AA_NUM {
                cover = Self::AA_2NUM - cover;
            }
        }
        if no_smooth {
            cover = if cover > Self::AA_MASK / 2 {
                Self::AA_MASK
            } else {
                0
            };
        }
        if cover > Self::AA_MASK {
            cover = Self::AA_MASK;
        }
        cover as u32
    }

    /// `rasterizer_scanline_aa::sort`
    #[inline]
    pub fn sort(&mut self) {
        self.outline.sort_cells();
    }

    /// `rasterizer_scanline_aa::rewind_scanlines`: closes the polygon, sorts
    /// the cells and goes to the first scanline. False when there is nothing
    /// to sweep.
    #[inline]
    pub fn rewind_scanlines(&mut self) -> bool {
        self.close_polygon();
        self.outline.sort_cells();
        if self.outline.total_cells() == 0 {
            return false;
        }
        self.cur_y = self.outline.min_y();
        true
    }

    /// `rasterizer_scanline_aa::navigate_scanline`
    #[inline]
    pub fn navigate_scanline(&mut self, y: i32) -> bool {
        self.close_polygon();
        self.outline.sort_cells();
        if self.outline.total_cells() == 0 || y < self.outline.min_y() || y > self.outline.max_y() {
            return false;
        }
        self.cur_y = y;
        true
    }

    /// `rasterizer_scanline_aa::sweep_scanline`: writes the next scanline
    /// that has anything on it to `sl`. False when there is none left.
    pub fn sweep_scanline<Sl: Scanline + ?Sized>(&mut self, sl: &mut Sl, no_smooth: bool) -> bool {
        loop {
            if self.cur_y > self.outline.max_y() {
                return false;
            }
            sl.reset_spans();
            let cells = self.outline.scanline_cells(self.cur_y as u32);
            let mut num_cells = cells.len();
            let mut index = 0usize;
            let mut cover = 0i32;
            while num_cells != 0 {
                let mut cur_cell = self.outline.cell(cells[index]);
                let mut x = cur_cell.x;
                let mut area = cur_cell.area;
                let mut seen_area_overflow = false;
                let mut seen_cover_overflow = false;
                if !Self::safe_add(&mut cover, cur_cell.cover) {
                    break;
                }
                loop {
                    num_cells -= 1;
                    if num_cells == 0 {
                        break;
                    }
                    index += 1;
                    cur_cell = self.outline.cell(cells[index]);
                    if cur_cell.x != x {
                        break;
                    }
                    if seen_area_overflow {
                        continue;
                    }
                    if !Self::safe_add(&mut area, cur_cell.area) {
                        seen_area_overflow = true;
                        continue;
                    }
                    if !Self::safe_add(&mut cover, cur_cell.cover) {
                        seen_cover_overflow = true;
                        break;
                    }
                }
                if seen_area_overflow {
                    continue;
                }
                if seen_cover_overflow {
                    break;
                }
                if area != 0 {
                    let alpha = self.calculate_alpha(
                        Self::calculate_area(cover, POLY_BASE_SHIFT + 1).wrapping_sub(area),
                        no_smooth,
                    );
                    if alpha != 0 {
                        sl.add_cell(x, alpha);
                    }
                    x = x.wrapping_add(1);
                }
                if num_cells != 0 && cur_cell.x > x {
                    let alpha = self.calculate_alpha(
                        Self::calculate_area(cover, POLY_BASE_SHIFT + 1),
                        no_smooth,
                    );
                    if alpha != 0 {
                        sl.add_span(x, cur_cell.x.wrapping_sub(x) as u32, alpha);
                    }
                }
            }
            if sl.num_spans() != 0 {
                break;
            }
            self.cur_y = self.cur_y.wrapping_add(1);
        }
        sl.finalize(self.cur_y);
        self.cur_y = self.cur_y.wrapping_add(1);
        true
    }

    /// `rasterizer_scanline_aa::add_path`
    pub fn add_path<VS: VertexSource + ?Sized>(&mut self, vs: &mut VS, path_id: u32) {
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        vs.rewind(path_id);
        loop {
            let cmd = vs.vertex(&mut x, &mut y);
            if is_stop(cmd) {
                break;
            }
            self.add_vertex(x, y, cmd);
        }
    }

    /// `rasterizer_scanline_aa::add_path_transformed`: `matrix` stands for
    /// the `const CFX_Matrix* pMatrix` of the original and is given what
    /// `CFX_Matrix::Transform` does, a point to a point.
    pub fn add_path_transformed<VS: VertexSource + ?Sized>(
        &mut self,
        vs: &mut VS,
        matrix: Option<&dyn Fn(f32, f32) -> (f32, f32)>,
        path_id: u32,
    ) {
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        vs.rewind(path_id);
        loop {
            let cmd = vs.vertex(&mut x, &mut y);
            if is_stop(cmd) {
                break;
            }
            if let Some(transform) = matrix
                && is_vertex(cmd)
            {
                (x, y) = transform(x, y);
            }
            self.add_vertex(x, y, cmd);
        }
    }

    /// `rasterizer_scanline_aa::move_to_no_clip`
    fn move_to_no_clip(&mut self, x: i32, y: i32) {
        if self.status == Status::LineTo {
            self.close_polygon_no_clip();
        }
        self.outline.move_to(x, y);
        self.clipped_start_x = x;
        self.clipped_start_y = y;
        self.status = Status::LineTo;
    }

    /// `rasterizer_scanline_aa::line_to_no_clip`
    fn line_to_no_clip(&mut self, x: i32, y: i32) {
        if self.status != Status::Initial {
            self.outline.line_to(x, y);
            self.status = Status::LineTo;
        }
    }

    /// `rasterizer_scanline_aa::close_polygon_no_clip`
    fn close_polygon_no_clip(&mut self) {
        if self.status == Status::LineTo {
            self.outline
                .line_to(self.clipped_start_x, self.clipped_start_y);
            self.status = Status::Closed;
        }
    }

    /// `rasterizer_scanline_aa::clip_segment`
    fn clip_segment(&mut self, x: i32, y: i32) {
        let flags = clipping_flags(x, y, &self.clip_box);
        if self.prev_flags == flags {
            if flags == 0 {
                if self.status == Status::Initial {
                    self.move_to_no_clip(x, y);
                } else {
                    self.line_to_no_clip(x, y);
                }
            }
        } else {
            let mut cx = [0i32; 4];
            let mut cy = [0i32; 4];
            let n = clip_liang_barsky(
                self.prev_x,
                self.prev_y,
                x,
                y,
                &self.clip_box,
                &mut cx,
                &mut cy,
            );
            for (&px, &py) in cx.iter().zip(&cy).take(n as usize) {
                if self.status == Status::Initial {
                    self.move_to_no_clip(px, py);
                } else {
                    self.line_to_no_clip(px, py);
                }
            }
        }
        self.prev_flags = flags;
        self.prev_x = x;
        self.prev_y = y;
    }

    /// `rasterizer_scanline_aa::calculate_area`: `cover << shift`, done
    /// unsigned so that it wraps.
    fn calculate_area(cover: i32, shift: i32) -> i32 {
        ((cover as u32) << shift) as i32
    }

    /// `rasterizer_scanline_aa::safe_add`: adds unless the sum overflows.
    fn safe_add(op1: &mut i32, op2: i32) -> bool {
        match op1.checked_add(op2) {
            Some(sum) => {
                *op1 = sum;
                true
            }
            None => false,
        }
    }
}
