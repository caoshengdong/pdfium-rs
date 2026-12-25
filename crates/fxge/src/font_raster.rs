// Copyright 2026 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Turns a glyph outline into a bitmap, as FreeType does it for PDFium's
//! `CFX_Face::RenderGlyph`.
//!
//! This is not a port of a file of PDFium. It follows the way FreeType's
//! smooth and monochrome rasterizers (src/smooth, src/raster) define their
//! results, so that the bitmaps are the same byte for byte: portions of this
//! software are copyright The FreeType Project (www.freetype.org), all
//! rights reserved; see licenses/FTL.TXT.
//!
//! - [`FontAntiAliasingMode::Normal`]: the exact area each pixel shares with
//!   the outline, in 256 levels. Coordinates have 8 bits after the point.
//! - [`FontAntiAliasingMode::Lcd`]: the same with pixels a third as wide,
//!   then smoothed along the line with five weights.
//! - [`FontAntiAliasingMode::Mono`]: the pixels whose centers are inside,
//!   and those that keep thin strokes from breaking up (drop-out control),
//!   in the way the font asks for.

use face::{DropOutMode, FixedMatrix, Glyph, Outline, OutlineSink, Vector};

use crate::font_util::FontAntiAliasingMode;

/// `kMaxGlyphDimension`: PDFium drops glyph bitmaps that are larger.
pub const MAX_GLYPH_DIMENSION: i64 = 2048;

/// A rendered glyph: what FreeType leaves in the bitmap of a glyph slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RasterizedGlyph {
    /// `bitmap_left`: the column of the leftmost pixels, from the origin.
    pub left: i32,
    /// `bitmap_top`: how far the top edge is above the origin.
    pub top: i32,
    /// Columns; for [`FontAntiAliasingMode::Lcd`] three for each pixel.
    pub width: i32,
    pub rows: i32,
    /// Bytes from row to row.
    pub pitch: u32,
    /// The rows from the top down: a byte per column, or a bit per column
    /// with the leftmost in the highest bit for
    /// [`FontAntiAliasingMode::Mono`].
    pub buffer: Vec<u8>,
}

/// Whether FreeType (2.15) applies `matrix` to glyphs. One that squeezes them
/// about 32 times more in one direction than in the other is ignored, so the
/// glyph comes out in the size it has without a matrix, except that some that
/// mirror the glyph are always applied. This is what FreeType was seen to do
/// for 160000 matrices.
pub fn is_matrix_applied(matrix: &FixedMatrix) -> bool {
    let FixedMatrix { xx, xy, yx, yy } = *matrix;
    let [xx, xy, yx, yy] = [xx, xy, yx, yy].map(i128::from);
    let straight = xx * yy;
    let crossed = xy * yx;
    let determinant = if straight.abs() > crossed.abs() {
        straight.abs() - crossed
    } else {
        straight - crossed
    };
    determinant < 0 || determinant * 32 > xx * xx + xy * xy + yx * yx + yy * yy
}

/// The box in whole pixels a glyph is drawn in (`ft_glyphslot_preset_bitmap`).
struct PixelBox {
    x_min: i64,
    y_min: i64,
    x_max: i64,
    y_max: i64,
}

fn get_pixel_box(outline: &Outline, anti_alias: FontAntiAliasingMode) -> PixelBox {
    // Pixels whose centers are inside, but at least one.
    fn mono_range(min: i64, max: i64) -> (i64, i64) {
        let mut low = (min + 31) >> 6;
        let mut high = (max + 32) >> 6;
        if low == high {
            if ((min + 31) & 63) - 31 + ((max + 32) & 63) - 32 < 0 {
                low -= 1;
            } else {
                high += 1;
            }
        }
        (low, high)
    }

    let cbox = outline.get_cbox();
    if anti_alias == FontAntiAliasingMode::Mono {
        let (x_min, x_max) = mono_range(cbox.x_min, cbox.x_max);
        let (y_min, y_max) = mono_range(cbox.y_min, cbox.y_max);
        return PixelBox {
            x_min,
            y_min,
            x_max,
            y_max,
        };
    }
    // Room for the LCD filter: two thirds of a pixel on each side.
    let padding = if anti_alias == FontAntiAliasingMode::Lcd {
        43
    } else {
        0
    };
    PixelBox {
        x_min: (cbox.x_min - padding) >> 6,
        y_min: cbox.y_min >> 6,
        x_max: (cbox.x_max + padding + 63) >> 6,
        y_max: (cbox.y_max + 63) >> 6,
    }
}

/// `FT_Render_Glyph` for a glyph that was loaded in 26.6 pixels: like
/// [`render_outline`], but with what the font says about how to draw it.
pub fn render_glyph(glyph: Glyph, anti_alias: FontAntiAliasingMode) -> Option<RasterizedGlyph> {
    render(
        glyph.outline,
        anti_alias,
        glyph.has_overlaps,
        &glyph.drop_out_modes,
    )
}

/// `FT_Render_Glyph` for an outline in 26.6 pixels with y going up. `None`
/// if there is nothing to draw, if FreeType reports an error, or if the
/// bitmap is larger than PDFium accepts.
pub fn render_outline(
    outline: Outline,
    anti_alias: FontAntiAliasingMode,
) -> Option<RasterizedGlyph> {
    render(outline, anti_alias, false, &[])
}

fn render(
    mut outline: Outline,
    anti_alias: FontAntiAliasingMode,
    has_overlaps: bool,
    drop_out_modes: &[DropOutMode],
) -> Option<RasterizedGlyph> {
    const MAX_COORD: u64 = 1 << 40;
    if outline
        .points
        .iter()
        .any(|p| p.x.unsigned_abs() > MAX_COORD || p.y.unsigned_abs() > MAX_COORD)
    {
        return None;
    }

    let pixel_box = get_pixel_box(&outline, anti_alias);
    if pixel_box.x_min < -0x8000
        || pixel_box.x_max > 0x7FFF
        || pixel_box.y_min < -0x8000
        || pixel_box.y_max > 0x7FFF
    {
        return None;
    }
    let is_lcd = anti_alias == FontAntiAliasingMode::Lcd;
    let width = (pixel_box.x_max - pixel_box.x_min) * if is_lcd { 3 } else { 1 };
    let rows = pixel_box.y_max - pixel_box.y_min;
    if width <= 0 || rows <= 0 || width > MAX_GLYPH_DIMENSION || rows > MAX_GLYPH_DIMENSION {
        return None;
    }
    // A glyph without an outline is one white pixel in mono.
    if !outline.points.is_empty() && outline.contours.last() != Some(&(outline.points.len() - 1)) {
        return None;
    }

    outline.translate(-pixel_box.x_min * 64, -pixel_box.y_min * 64);
    let columns = width as usize;
    let lines = rows as usize;
    let (pitch, buffer) = match anti_alias {
        FontAntiAliasingMode::Mono => {
            let pitch = columns.div_ceil(16) * 2;
            (
                pitch,
                render_mono(&outline, columns, lines, pitch, drop_out_modes)?,
            )
        }
        FontAntiAliasingMode::Normal if has_overlaps => {
            (columns, render_overlaps(outline, columns, lines)?)
        }
        FontAntiAliasingMode::Normal => (columns, render_smooth(&outline, columns, 0, lines)?),
        FontAntiAliasingMode::Lcd => {
            for point in &mut outline.points {
                point.x *= 3;
            }
            let mut buffer = render_smooth(&outline, columns, 0, lines)?;
            for row in buffer.chunks_exact_mut(columns) {
                filter_lcd_row(row);
            }
            (columns, buffer)
        }
    };
    Some(RasterizedGlyph {
        left: pixel_box.x_min as i32,
        top: pixel_box.y_max as i32,
        width: width as i32,
        rows: rows as i32,
        pitch: pitch as u32,
        buffer,
    })
}

/// `FT_LCD_FILTER_DEFAULT`, as `ft_smooth_lcd_spans` applies it: every value
/// is spread over its neighbors.
fn filter_lcd_row(row: &mut [u8]) {
    const LCD_FILTER_WEIGHTS: [u32; 5] = [8, 77, 86, 77, 8];
    // The values at the two columns to the left of the one that is written.
    let raw = row.to_vec();
    row.fill(0);
    for (x, &coverage) in raw.iter().enumerate() {
        if coverage == 0 {
            continue;
        }
        for (i, weight) in LCD_FILTER_WEIGHTS.iter().enumerate() {
            if let Some(dest) = (x + i).checked_sub(2).and_then(|x| row.get_mut(x)) {
                *dest = dest.saturating_add(((u32::from(coverage) * weight + 85) >> 8) as u8);
            }
        }
    }
}

// ---- The smooth rasterizer -----------------------------------------------

const PIXEL_BITS: u32 = 8;
const ONE_PIXEL: i64 = 1 << PIXEL_BITS;

/// What the outline covers of one pixel, and of all pixels to its right.
#[derive(Clone, Copy, Default)]
struct Cell {
    /// How far the lines through the pixel go up, in 256ths of a pixel.
    cover: i32,
    /// Twice the area to the left of these lines.
    area: i32,
}

struct SmoothRaster {
    columns: usize,
    /// The lowest line that is drawn.
    first_line: i64,
    lines: usize,
    /// Rows from the bottom up.
    cells: Vec<Cell>,
    x: i64,
    y: i64,
}

/// `ft_smooth_overlap_spans`: where contours overlap, the areas they share
/// with a pixel do not add up to what they cover together. So each pixel is
/// made from 4 x 4 smaller ones, for which that matters less.
fn render_overlaps(mut outline: Outline, columns: usize, lines: usize) -> Option<Vec<u8>> {
    const SCALE: usize = 4;
    /// Lines that are drawn at a time.
    const BAND: usize = 64;

    if columns * SCALE > 0x7FFF {
        return None;
    }
    for point in &mut outline.points {
        point.x *= SCALE as i64;
        point.y *= SCALE as i64;
    }
    let mut buffer = vec![0u8; columns * lines];
    // From the bottom up.
    for (band, rows) in buffer.rchunks_mut(columns * BAND).enumerate() {
        let samples = render_smooth(
            &outline,
            columns * SCALE,
            (band * BAND * SCALE) as i64,
            rows.len() / columns * SCALE,
        )?;
        for (y, line) in samples.chunks_exact(columns * SCALE).enumerate() {
            let row = &mut rows[y / SCALE * columns..][..columns];
            for (value, samples) in row.iter_mut().zip(line.as_chunks::<SCALE>().0) {
                for &sample in samples {
                    let cover = (u16::from(sample) + 8) / 16;
                    let sum = u16::from(*value) + cover;
                    *value = (sum - (sum >> 8)) as u8;
                }
            }
        }
    }
    Some(buffer)
}

/// The `lines` lines of the bitmap from `first_line` up.
fn render_smooth(
    outline: &Outline,
    columns: usize,
    first_line: i64,
    lines: usize,
) -> Option<Vec<u8>> {
    let mut raster = SmoothRaster {
        columns,
        first_line,
        lines,
        cells: vec![Cell::default(); columns * lines],
        x: 0,
        y: 0,
    };
    outline.decompose(&mut raster).ok()?;

    let mut buffer = vec![0u8; columns * lines];
    for (row, cells) in buffer
        .chunks_exact_mut(columns)
        .rev()
        .zip(raster.cells.chunks_exact(columns))
    {
        let mut cover = 0i32;
        for (value, cell) in row.iter_mut().zip(cells) {
            cover = cover.wrapping_add(cell.cover.wrapping_mul(2 * ONE_PIXEL as i32));
            // The nonzero winding rule: how much is covered either way
            // round, at most all of it.
            let coverage = cover.wrapping_sub(cell.area) >> (2 * PIXEL_BITS + 1 - 8);
            let coverage = if coverage < 0 { !coverage } else { coverage };
            *value = coverage.min(255) as u8;
        }
    }
    Some(buffer)
}

impl SmoothRaster {
    /// Adds the part of a line inside the pixel (`ex`, `ey`), from
    /// (`fx1`, `fy1`) to (`fx2`, `fy2`) of it.
    fn integrate(&mut self, ex: i64, ey: i64, fx1: i64, fy1: i64, fx2: i64, fy2: i64) {
        let ey = ey - self.first_line;
        if ey < 0 || ey >= self.lines as i64 || ex >= self.columns as i64 {
            return;
        }
        let cover = (fy2 - fy1) as i32;
        // Left of the bitmap only the height counts.
        let area = if ex < 0 {
            0
        } else {
            cover * (fx1 + fx2) as i32
        };
        let cell = &mut self.cells[ey as usize * self.columns + ex.max(0) as usize];
        cell.cover = cell.cover.wrapping_add(cover);
        cell.area = cell.area.wrapping_add(area);
    }

    /// `gray_render_line`: follows a line from pixel to pixel. Where it
    /// crosses an edge, the position along the edge is rounded down.
    fn render_line(&mut self, to: Vector) {
        let (dx, dy) = (to.x - self.x, to.y - self.y);
        let (mut ex, mut ey) = (self.x >> PIXEL_BITS, self.y >> PIXEL_BITS);
        let (end_ex, end_ey) = (to.x >> PIXEL_BITS, to.y >> PIXEL_BITS);
        let (mut fx, mut fy) = (self.x & (ONE_PIXEL - 1), self.y & (ONE_PIXEL - 1));
        self.x = to.x;
        self.y = to.y;
        if dy == 0 {
            return;
        }

        if dx == 0 {
            while ey != end_ey {
                if dy > 0 {
                    self.integrate(ex, ey, fx, fy, fx, ONE_PIXEL);
                    fy = 0;
                    ey += 1;
                } else {
                    self.integrate(ex, ey, fx, fy, fx, 0);
                    fy = ONE_PIXEL;
                    ey -= 1;
                }
            }
        } else {
            // The cross product of the direction and the way from the start
            // of the line to the lower left corner of the pixel tells which
            // edge the line leaves the pixel through.
            let mut prod = dx * fy - dy * fx;
            while ex != end_ex || ey != end_ey {
                if prod <= 0 && prod - dx * ONE_PIXEL > 0 {
                    // Left.
                    let fy2 = divide(-prod, -dx);
                    prod -= dy * ONE_PIXEL;
                    self.integrate(ex, ey, fx, fy, 0, fy2);
                    fx = ONE_PIXEL;
                    fy = fy2;
                    ex -= 1;
                } else if prod - dx * ONE_PIXEL <= 0 && prod - dx * ONE_PIXEL + dy * ONE_PIXEL > 0 {
                    // Up.
                    prod -= dx * ONE_PIXEL;
                    let fx2 = divide(-prod, dy);
                    self.integrate(ex, ey, fx, fy, fx2, ONE_PIXEL);
                    fx = fx2;
                    fy = 0;
                    ey += 1;
                } else if prod - dx * ONE_PIXEL + dy * ONE_PIXEL <= 0 && prod + dy * ONE_PIXEL >= 0
                {
                    // Right.
                    prod += dy * ONE_PIXEL;
                    let fy2 = divide(prod, dx);
                    self.integrate(ex, ey, fx, fy, ONE_PIXEL, fy2);
                    fx = 0;
                    fy = fy2;
                    ex += 1;
                } else {
                    // Down.
                    let fx2 = divide(prod, -dy);
                    prod += dx * ONE_PIXEL;
                    self.integrate(ex, ey, fx, fy, fx2, 0);
                    fx = fx2;
                    fy = ONE_PIXEL;
                    ey -= 1;
                }
            }
        }
        self.integrate(
            ex,
            ey,
            fx,
            fy,
            to.x & (ONE_PIXEL - 1),
            to.y & (ONE_PIXEL - 1),
        );
    }
}

/// `UPSCALE`: from 6 bits after the point to 8.
fn upscale(v: Vector) -> Vector {
    Vector::new(v.x * 4, v.y * 4)
}

/// `FT_UDIV`: a division whose result is at most [`ONE_PIXEL`], done with the
/// reciprocal of `b`. That is rounded down, so an exact result comes out one
/// less.
fn divide(a: i64, b: i64) -> i64 {
    (a * (0xFFFF_FFFF / b)) >> 32
}

impl OutlineSink for SmoothRaster {
    fn move_to(&mut self, to: Vector) {
        let to = upscale(to);
        self.x = to.x;
        self.y = to.y;
    }

    fn line_to(&mut self, to: Vector) {
        let to = upscale(to);
        self.render_line(to);
    }

    /// `gray_render_conic`: 2^n lines between points at even steps of the
    /// parameter, enough to be within a 16th of a pixel or so.
    fn conic_to(&mut self, control: Vector, to: Vector) {
        let (p0, p1, p2) = (Vector::new(self.x, self.y), upscale(control), upscale(to));
        let (ax, ay) = (p0.x - 2 * p1.x + p2.x, p0.y - 2 * p1.y + p2.y);
        let mut deviation = ax.abs().max(ay.abs());
        let mut shift = 0u32;
        while deviation > ONE_PIXEL / 4 {
            deviation >>= 2;
            shift += 1;
        }
        let steps = 1i64 << shift;
        for i in 1..=steps {
            // p0 + 2 t (p1 - p0) + t^2 (p0 - 2 p1 + p2) with t = i / steps.
            let at = |p0: i64, p1: i64, a: i64| {
                p0 + ((2 * (p1 - p0) * i * steps + a * i * i) >> (2 * shift))
            };
            let point = Vector::new(at(p0.x, p1.x, ax), at(p0.y, p1.y, ay));
            self.render_line(point);
        }
    }

    /// `gray_render_cubic`: halves the curve until its control points are
    /// within half a pixel of where they are for a straight line.
    fn cubic_to(&mut self, control1: Vector, control2: Vector, to: Vector) {
        /// Curves that are still to be drawn, the next one last. Each
        /// halving divides the deviation by 4, so this many are never
        /// reached.
        const MAX_DEPTH: usize = 32;

        let mut arcs = vec![[
            Vector::new(self.x, self.y),
            upscale(control1),
            upscale(control2),
            upscale(to),
        ]];
        while let Some(arc) = arcs.pop() {
            let [p0, p1, p2, p3] = arc;
            // The control points of the curve from its end to its start, as
            // FreeType stores it.
            let is_flat = |p0: i64, p1: i64, p2: i64, p3: i64| {
                (2 * p3 - 3 * p2 + p0).abs() <= ONE_PIXEL / 2
                    && (p3 - 3 * p1 + 2 * p0).abs() <= ONE_PIXEL / 2
            };
            if arcs.len() >= MAX_DEPTH
                || (is_flat(p0.x, p1.x, p2.x, p3.x) && is_flat(p0.y, p1.y, p2.y, p3.y))
            {
                self.render_line(p3);
                continue;
            }
            let (first, second) = split_cubic(arc);
            arcs.push(second);
            arcs.push(first);
        }
    }
}

/// Halves a cubic curve, rounding down.
fn split_cubic(arc: [Vector; 4]) -> ([Vector; 4], [Vector; 4]) {
    let split = |p0: i64, p1: i64, p2: i64, p3: i64| {
        let (a, b, c) = (p0 + p1, p1 + p2, p2 + p3);
        let (d, e) = (a + b, b + c);
        [a >> 1, d >> 2, (d + e) >> 3, e >> 2, c >> 1]
    };
    let [p0, p1, p2, p3] = arc;
    let x = split(p0.x, p1.x, p2.x, p3.x);
    let y = split(p0.y, p1.y, p2.y, p3.y);
    let q = |i: usize| Vector::new(x[i], y[i]);
    ([p0, q(0), q(1), q(2)], [q(2), q(3), q(4), p3])
}

/// Halves a quadratic curve, rounding down.
fn split_conic(arc: [Vector; 3]) -> ([Vector; 3], [Vector; 3]) {
    let split = |p0: i64, p1: i64, p2: i64| {
        let (a, b) = (p0 + p1, p1 + p2);
        [a >> 1, (a + b) >> 2, b >> 1]
    };
    let [p0, p1, p2] = arc;
    let x = split(p0.x, p1.x, p2.x);
    let y = split(p0.y, p1.y, p2.y);
    let q = |i: usize| Vector::new(x[i], y[i]);
    ([p0, q(0), q(1)], [q(1), q(2), p2])
}

// ---- The monochrome rasterizer --------------------------------------------

const PRECISION_BITS: u32 = 6;
const PRECISION: i64 = 1 << PRECISION_BITS;
const PRECISION_HALF: i64 = PRECISION / 2;
/// Curves are halved until they are neither higher nor wider than this.
const PRECISION_STEP: i64 = 32;
/// Spans that are longer than a pixel by less than this cover only one.
const PRECISION_JITTER: i64 = 2;

fn floor(x: i64) -> i64 {
    x & -PRECISION
}

fn ceiling(x: i64) -> i64 {
    (x + PRECISION - 1) & -PRECISION
}

fn frac(x: i64) -> i64 {
    x & (PRECISION - 1)
}

fn trunc(x: i64) -> i64 {
    x >> PRECISION_BITS
}

fn is_bottom_overshoot(y: i64) -> bool {
    ceiling(y) - y >= PRECISION_HALF
}

fn is_top_overshoot(y: i64) -> bool {
    y - floor(y) >= PRECISION_HALF
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Unknown,
    Ascending,
    Descending,
}

/// `TProfile`: a run of the outline that goes only up or only down, as the
/// places where it crosses the scan lines.
struct Profile {
    is_up: bool,
    overshoot_top: bool,
    overshoot_bottom: bool,
    drop_out_mode: DropOutMode,
    /// The first scan line of the run, from its own start.
    start: i64,
    crossings: Vec<i64>,
    /// The next run of the same contour.
    next: usize,
}

/// Halves a curve of `N` points.
type SplitArc<const N: usize> = fn([Vector; N]) -> ([Vector; N], [Vector; N]);

/// `TWorker`: follows the outline and collects the profiles.
struct MonoRaster<'a> {
    flipped: bool,
    /// The mode of each contour from the next one on.
    drop_out_modes: std::slice::Iter<'a, DropOutMode>,
    /// That of the contour.
    drop_out_mode: DropOutMode,
    max_y: i64,
    profiles: Vec<Profile>,
    /// The first profile of the contour.
    first_profile: usize,
    direction: Direction,
    /// The profile has no crossings so far.
    fresh: bool,
    /// The last crossing is the end of the last line.
    joint: bool,
    last_x: i64,
    last_y: i64,
}

impl MonoRaster<'_> {
    fn point(&self, v: Vector) -> Vector {
        if self.flipped {
            Vector::new(v.y, v.x)
        } else {
            v
        }
    }

    fn new_profile(&mut self, direction: Direction, overshoot: bool) {
        let is_up = direction == Direction::Ascending;
        self.profiles.push(Profile {
            is_up,
            overshoot_top: !is_up && overshoot,
            overshoot_bottom: is_up && overshoot,
            drop_out_mode: self.drop_out_mode,
            start: 0,
            crossings: Vec::new(),
            next: self.profiles.len() + 1,
        });
        self.direction = direction;
        self.fresh = true;
        self.joint = false;
    }

    /// Drops the profile if it has no crossings.
    fn end_profile(&mut self, overshoot: bool) {
        self.joint = false;
        if let Some(profile) = self.profiles.last_mut() {
            if profile.crossings.is_empty() {
                self.profiles.pop();
            } else if profile.is_up {
                profile.overshoot_top |= overshoot;
            } else {
                profile.overshoot_bottom |= overshoot;
            }
        }
    }

    /// Starts a new profile if the outline turns at height `y`.
    fn set_direction(&mut self, direction: Direction, y: i64) {
        if self.direction == direction {
            return;
        }
        let overshoot = if direction == Direction::Ascending {
            is_bottom_overshoot(y)
        } else {
            is_top_overshoot(y)
        };
        if self.direction != Direction::Unknown {
            self.end_profile(overshoot);
        }
        self.new_profile(direction, overshoot);
    }

    /// Ends the contour, whose last and first profile may be one.
    fn end_contour(&mut self) {
        if self.direction == Direction::Unknown {
            return;
        }
        let last_y = self.last_y;
        let first = self.first_profile;
        if frac(last_y) == 0
            && (0..=self.max_y).contains(&last_y)
            && self.profiles.len() > first
            && let Some(is_up) = self.profiles.last().map(|profile| profile.is_up)
            && self.profiles[first].is_up == is_up
            && let Some(profile) = self.profiles.last_mut()
        {
            profile.crossings.pop();
        }
        let overshoot = if self.direction == Direction::Ascending {
            is_top_overshoot(last_y)
        } else {
            is_bottom_overshoot(last_y)
        };
        self.end_profile(overshoot);
        if self.profiles.len() > first
            && let Some(profile) = self.profiles.last_mut()
        {
            profile.next = first;
        }
    }

    fn set_start(&mut self, line: i64) {
        if self.fresh {
            if let Some(profile) = self.profiles.last_mut() {
                profile.start = line;
            }
            self.fresh = false;
        }
    }

    fn push(&mut self, x: i64) {
        if let Some(profile) = self.profiles.last_mut() {
            profile.crossings.push(x);
        }
    }

    fn drop_joint(&mut self) {
        if self.joint {
            if let Some(profile) = self.profiles.last_mut() {
                profile.crossings.pop();
            }
            self.joint = false;
        }
    }

    /// `Line_Up`: the crossings of a line that goes up.
    fn line_up(&mut self, x1: i64, y1: i64, x2: i64, y2: i64, min_y: i64, max_y: i64) {
        let dx = x2 - x1;
        let dy = y2 - y1;
        if dy <= 0 || y2 < min_y || y1 > max_y {
            return;
        }
        let (mut e1, f1) = if y1 < min_y {
            (trunc(min_y), 0)
        } else {
            (trunc(y1), frac(y1))
        };
        let (e2, f2) = if y2 > max_y {
            (trunc(max_y), 0)
        } else {
            (trunc(y2), frac(y2))
        };
        if f1 > 0 {
            if e1 == e2 {
                return;
            }
            e1 += 1;
        } else {
            self.drop_joint();
        }
        self.joint = f2 == 0;
        self.set_start(e1);

        for line in e1..=e2 {
            self.push(x1 + mul_div(dx, line * PRECISION - y1, dy));
        }
    }

    /// `Bezier_Up`: the crossings of a curve of `N` points that goes up.
    fn bezier_up<const N: usize>(
        &mut self,
        arc: [Vector; N],
        split: SplitArc<N>,
        min_y: i64,
        max_y: i64,
    ) {
        let (y1, y2) = (arc[0].y, arc[N - 1].y);
        if y2 < min_y || y1 > max_y {
            return;
        }
        let end = floor(y2).min(max_y);
        let mut e = min_y;
        let mut first = min_y;
        if y1 >= min_y {
            e = ceiling(y1);
            first = e;
            if frac(y1) == 0 {
                self.drop_joint();
                self.push(arc[0].x);
                e += PRECISION;
            }
        }
        self.set_start(trunc(first));
        if end < e {
            return;
        }

        let mut arcs = vec![arc];
        while let Some(arc) = arcs.pop() {
            self.joint = false;
            let (start, stop) = (arc[0], arc[N - 1]);
            if stop.y > e {
                if stop.y - start.y > PRECISION_STEP || (stop.x - start.x).abs() > PRECISION_STEP {
                    let (lower, upper) = split(arc);
                    arcs.push(upper);
                    arcs.push(lower);
                } else {
                    let (dx, dy) = (stop.x - start.x, stop.y - start.y);
                    self.push(stop.x + mul_div(dx, e - stop.y, dy));
                    e += PRECISION;
                }
            } else if stop.y == e {
                self.joint = true;
                self.push(stop.x);
                e += PRECISION;
            }
            if e > end {
                break;
            }
        }
    }

    fn line(&mut self, to: Vector) {
        let (x, y) = (to.x, to.y);
        if y != self.last_y {
            let direction = if y > self.last_y {
                Direction::Ascending
            } else {
                Direction::Descending
            };
            self.set_direction(direction, self.last_y);
            if direction == Direction::Ascending {
                self.line_up(self.last_x, self.last_y, x, y, 0, self.max_y);
            } else {
                let was_fresh = self.fresh;
                self.line_up(self.last_x, -self.last_y, x, -y, -self.max_y, 0);
                self.negate_start(was_fresh);
            }
        }
        self.last_x = x;
        self.last_y = y;
    }

    fn negate_start(&mut self, was_fresh: bool) {
        if was_fresh
            && !self.fresh
            && let Some(profile) = self.profiles.last_mut()
        {
            profile.start = -profile.start;
        }
    }

    /// `Conic_To` and `Cubic_To`: halves the curve until each part goes only
    /// up or only down.
    fn curve<const N: usize>(&mut self, arc: [Vector; N], split: SplitArc<N>) {
        const MAX_DEPTH: usize = 64;
        let end = arc[N - 1];
        let mut arcs = vec![arc];
        while let Some(arc) = arcs.pop() {
            let (y1, y2) = (arc[0].y, arc[N - 1].y);
            // Only a turn that is beyond another scan line counts.
            let (y_min, y_max) = (floor(y1.min(y2)), ceiling(y1.max(y2)));
            if arcs.len() < MAX_DEPTH && arc[1..N - 1].iter().any(|p| p.y < y_min || p.y > y_max) {
                let (first, second) = split(arc);
                arcs.push(second);
                arcs.push(first);
            } else if y1 < y2 {
                self.set_direction(Direction::Ascending, y1);
                self.bezier_up(arc, split, 0, self.max_y);
            } else if y1 > y2 {
                self.set_direction(Direction::Descending, y1);
                let was_fresh = self.fresh;
                let mirrored = arc.map(|p| Vector::new(p.x, -p.y));
                self.bezier_up(mirrored, split, -self.max_y, 0);
                self.negate_start(was_fresh);
            }
        }
        self.last_x = end.x;
        self.last_y = end.y;
    }
}

/// `a` * `b` / `c`, rounded towards zero.
fn mul_div(a: i64, b: i64, c: i64) -> i64 {
    (i128::from(a) * i128::from(b) / i128::from(c)) as i64
}

impl OutlineSink for MonoRaster<'_> {
    fn move_to(&mut self, to: Vector) {
        self.end_contour();
        self.direction = Direction::Unknown;
        self.first_profile = self.profiles.len();
        self.drop_out_mode = self.drop_out_modes.next().copied().unwrap_or_default();
        let to = self.point(to);
        self.last_x = to.x;
        self.last_y = to.y;
    }

    fn line_to(&mut self, to: Vector) {
        self.line(self.point(to));
    }

    fn conic_to(&mut self, control: Vector, to: Vector) {
        let from = Vector::new(self.last_x, self.last_y);
        self.curve([from, self.point(control), self.point(to)], split_conic);
    }

    fn cubic_to(&mut self, control1: Vector, control2: Vector, to: Vector) {
        let from = Vector::new(self.last_x, self.last_y);
        self.curve(
            [
                from,
                self.point(control1),
                self.point(control2),
                self.point(to),
            ],
            split_cubic,
        );
    }
}

/// The 1bpp bitmap that is drawn into, rows from the bottom up.
struct MonoTarget {
    columns: usize,
    lines: usize,
    pitch: usize,
    buffer: Vec<u8>,
    flipped: bool,
}

impl MonoTarget {
    /// The pixel at `x` of scan line `y`, or the other way round in the
    /// sweep that goes from left to right.
    fn position(&self, x: i64, y: i64) -> Option<(usize, u8)> {
        let (column, line) = if self.flipped { (y, x) } else { (x, y) };
        let column = usize::try_from(column).ok().filter(|&c| c < self.columns)?;
        let line = usize::try_from(line).ok().filter(|&l| l < self.lines)?;
        Some((
            (self.lines - 1 - line) * self.pitch + column / 8,
            0x80 >> (column % 8),
        ))
    }

    fn is_set(&self, x: i64, y: i64) -> bool {
        self.position(x, y)
            .is_some_and(|(index, bit)| self.buffer[index] & bit != 0)
    }

    fn set(&mut self, x: i64, y: i64) {
        if let Some((index, bit)) = self.position(x, y) {
            self.buffer[index] |= bit;
        }
    }

    /// How many pixels a scan line has.
    fn limit(&self) -> i64 {
        (if self.flipped {
            self.lines
        } else {
            self.columns
        }) as i64
    }

    /// `Vertical_Sweep_Span`, `Horizontal_Sweep_Span`.
    fn span(&mut self, y: i64, x1: i64, x2: i64) {
        let e1 = ceiling(x1);
        let mut e2 = floor(x2);
        if self.flipped {
            // The first sweep does not see lines along a row of pixel
            // centers, so what ends exactly at a center is drawn here.
            if x1 == e1 {
                self.set(trunc(e1), y);
            }
            if x2 == e2 {
                self.set(trunc(e2), y);
            }
            return;
        }
        if x2 - x1 - PRECISION < PRECISION_JITTER && e1 != x1 && e2 != x2 {
            e2 = e1;
        }
        let first = trunc(e1).max(0);
        let last = trunc(e2).min(self.limit() - 1);
        for x in first..=last {
            self.set(x, y);
        }
    }

    /// `Vertical_Sweep_Drop`, `Horizontal_Sweep_Drop`: draws one pixel for a
    /// part of the outline that is between two pixel centers, if the mode of
    /// the contour on the left is for it.
    fn drop_out(&mut self, y: i64, x1: i64, x2: i64, left: &ActiveProfile, right: &ActiveProfile) {
        let e1 = ceiling(x1);
        let e2 = floor(x2);
        let mut pixel = e1;
        if e1 > e2 {
            if e1 != e2 + PRECISION {
                return;
            }
            let mode = left.drop_out_mode;
            if matches!(mode, DropOutMode::Simple | DropOutMode::Smart) {
                // Not at the ends of strokes.
                let is_wide = x2 - x1 >= PRECISION_HALF;
                // Upper stub.
                if left.next == right.index
                    && left.lines_left == 0
                    && !(left.overshoot_top && is_wide)
                {
                    return;
                }
                // Lower stub.
                if right.next == left.index
                    && left.start == y
                    && !(left.overshoot_bottom && is_wide)
                {
                    return;
                }
            }
            pixel = match mode {
                DropOutMode::Simple | DropOutMode::SimpleWithStubs => e2,
                // The one that is nearer.
                DropOutMode::Smart | DropOutMode::SmartWithStubs => {
                    floor((x1 + x2 - 1) / 2 + PRECISION_HALF)
                }
                DropOutMode::None => return,
            };

            // Inside of the bitmap rather than outside of it.
            if pixel < 0 {
                pixel = e1;
            } else if trunc(pixel) >= self.limit() {
                pixel = e2;
            }
            let other = if pixel == e1 { e2 } else { e1 };
            if self.is_set(trunc(other), y) {
                return;
            }
        }
        self.set(trunc(pixel), y);
    }
}

/// A profile on the scan line being drawn.
struct ActiveProfile {
    index: usize,
    next: usize,
    start: i64,
    /// The scan lines above this one.
    lines_left: usize,
    overshoot_top: bool,
    overshoot_bottom: bool,
    drop_out_mode: DropOutMode,
    x: i64,
}

/// `ft_black_render`
fn render_mono(
    outline: &Outline,
    columns: usize,
    lines: usize,
    pitch: usize,
    drop_out_modes: &[DropOutMode],
) -> Option<Vec<u8>> {
    // Pixel centers are at whole coordinates.
    let mut outline = outline.clone();
    for point in &mut outline.points {
        point.x = point.x * (PRECISION / 64) - PRECISION_HALF;
        point.y = point.y * (PRECISION / 64) - PRECISION_HALF;
    }

    let mut target = MonoTarget {
        columns,
        lines,
        pitch,
        buffer: vec![0u8; pitch * lines],
        flipped: false,
    };
    for flipped in [false, true] {
        target.flipped = flipped;
        let scan_lines = if flipped { columns } else { lines };
        let mut raster = MonoRaster {
            flipped,
            drop_out_modes: drop_out_modes.iter(),
            drop_out_mode: DropOutMode::default(),
            max_y: (scan_lines as i64 - 1) * PRECISION,
            profiles: Vec::new(),
            first_profile: 0,
            direction: Direction::Unknown,
            fresh: false,
            joint: false,
            last_x: 0,
            last_y: 0,
        };
        outline.decompose(&mut raster).ok()?;
        raster.end_contour();
        draw_sweep(&mut raster.profiles, scan_lines, &mut target);
    }
    Some(target.buffer)
}

/// `Draw_Sweep`: on every scan line, pairs the profiles that go up with
/// those that go down, from left to right.
fn draw_sweep(profiles: &mut [Profile], scan_lines: usize, target: &mut MonoTarget) {
    let mut starts: Vec<Vec<usize>> = vec![Vec::new(); scan_lines];
    for (index, profile) in profiles.iter_mut().enumerate() {
        // From the bottom up.
        if !profile.is_up {
            profile.start -= profile.crossings.len() as i64 - 1;
            profile.crossings.reverse();
        }
        if let Some(list) = usize::try_from(profile.start)
            .ok()
            .and_then(|start| starts.get_mut(start))
        {
            list.push(index);
        }
    }

    let mut left: Vec<ActiveProfile> = Vec::new();
    let mut right: Vec<ActiveProfile> = Vec::new();
    for (y, new_profiles) in starts.iter().enumerate() {
        for &index in new_profiles {
            let profile = &profiles[index];
            let list = if profile.is_up { &mut left } else { &mut right };
            list.push(ActiveProfile {
                index,
                next: profile.next,
                start: profile.start,
                lines_left: 0,
                overshoot_top: profile.overshoot_top,
                overshoot_bottom: profile.overshoot_bottom,
                drop_out_mode: profile.drop_out_mode,
                x: 0,
            });
        }
        let y = y as i64;
        for list in [&mut left, &mut right] {
            list.retain_mut(|active| {
                let crossings = &profiles[active.index].crossings;
                let line = (y - active.start) as usize;
                let Some(&x) = crossings.get(line) else {
                    return false;
                };
                active.x = x;
                active.lines_left = crossings.len() - 1 - line;
                true
            });
            list.sort_by_key(|active| active.x);
        }

        let mut drop_outs = Vec::new();
        for (left, right) in left.iter().zip(&right) {
            let x1 = left.x.min(right.x);
            let x2 = left.x.max(right.x);
            let e1 = floor(x1);
            let e2 = ceiling(x2);
            if x2 - x1 <= PRECISION && e1 != x1 && e2 != x2 && (e1 > e2 || e2 == e1 + PRECISION) {
                drop_outs.push((x1, x2, left, right));
                continue;
            }
            target.span(y, x1, x2);
        }
        for (x1, x2, left, right) in drop_outs {
            target.drop_out(y, x1, x2, left, right);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use face::PointTag;

    fn polygon(points: &[(i64, i64)]) -> Outline {
        Outline {
            points: points.iter().map(|&(x, y)| Vector::new(x, y)).collect(),
            tags: vec![PointTag::On; points.len()],
            contours: vec![points.len() - 1],
        }
    }

    #[test]
    fn areas_are_exact() {
        // From (0.5, 0.25) to (2, 1.5) in pixels.
        let square = polygon(&[(32, 16), (32, 96), (128, 96), (128, 16)]);
        let glyph = render_outline(square.clone(), FontAntiAliasingMode::Normal).unwrap();
        assert_eq!(
            (0, 2, 2, 2),
            (glyph.left, glyph.top, glyph.width, glyph.rows)
        );
        assert_eq!(vec![64, 128, 96, 192], glyph.buffer);

        // The other way round.
        let mut reversed = square;
        reversed.points.reverse();
        let glyph = render_outline(reversed, FontAntiAliasingMode::Normal).unwrap();
        assert_eq!(vec![63, 127, 95, 191], glyph.buffer);
    }

    #[test]
    fn mono_uses_pixel_centers() {
        let square = polygon(&[(32, 16), (32, 96), (128, 96), (128, 16)]);
        let glyph = render_outline(square, FontAntiAliasingMode::Mono).unwrap();
        assert_eq!(
            (0, 2, 2, 2),
            (glyph.left, glyph.top, glyph.width, glyph.rows)
        );
        assert_eq!(2, glyph.pitch);
        assert_eq!(vec![0xC0, 0, 0xC0, 0], glyph.buffer);
    }

    #[test]
    fn lcd_filter_keeps_full_coverage() {
        let mut row = [0, 0, 255, 255, 255, 255, 255, 255, 0, 0];
        filter_lcd_row(&mut row);
        // The weights add up to 256.
        assert_eq!(&[255, 255], &row[4..6]);
        assert_eq!(8, row[0]);
    }

    #[test]
    fn squeezing_matrices_are_not_applied() {
        let is_applied = |xx, xy, yx, yy| is_matrix_applied(&FixedMatrix { xx, xy, yx, yy });
        assert!(is_applied(1260, 0, 0, 40000));
        assert!(!is_applied(1250, 0, 0, 40000));
        assert!(!is_applied(1240, 0, 0, -40000));
        assert!(!is_applied(0, 300, -40000, 0));
        assert!(is_applied(0, 300, 40000, 0));
        assert!(!is_applied(0, 0, 0, 0));
        assert!(is_applied(1, 0, 0, 1));
        assert!(!is_applied(i64::MIN, 0, 0, i64::MIN / 64));
    }

    #[test]
    fn nothing_to_draw() {
        for mode in [FontAntiAliasingMode::Normal, FontAntiAliasingMode::Lcd] {
            assert_eq!(None, render_outline(Outline::new(), mode));
        }
        // FreeType makes one white pixel of it.
        let pixel = render_outline(Outline::new(), FontAntiAliasingMode::Mono).unwrap();
        assert_eq!((1, 1), (pixel.width, pixel.rows));
        assert!(pixel.buffer.iter().all(|&byte| byte == 0));
        // Too large.
        let large = polygon(&[(0, 0), (0, 2049 * 64), (64, 64)]);
        assert_eq!(None, render_outline(large, FontAntiAliasingMode::Normal));
        let far = polygon(&[(i64::MIN, 0), (0, i64::MAX), (64, 64)]);
        assert_eq!(None, render_outline(far, FontAntiAliasingMode::Normal));
    }
}
