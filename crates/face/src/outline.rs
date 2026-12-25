// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port: the glyph outline that FreeType hands to PDFium (`FT_Outline`)
// and the operations PDFium applies to it in core/fxge/cfx_face.cpp
// (`FT_Outline_Decompose`, `FT_Outline_Embolden`, `FT_Outline_Transform`,
// `FT_Outline_Get_CBox`), written from their documented behaviour.

//! Glyph outlines: points with curve tags, grouped in closed contours.

use crate::fixed::{mul_div, mul_fix, vector_norm_len};

/// `FT_Vector`: a point or a distance, in font units or in 26.6 pixels
/// depending on how the glyph was loaded. y grows upwards.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Vector {
    pub x: i64,
    pub y: i64,
}

impl Vector {
    pub const fn new(x: i64, y: i64) -> Self {
        Self { x, y }
    }
}

/// `FT_BBox`: the smallest rectangle around a set of points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BBox {
    pub x_min: i64,
    pub y_min: i64,
    pub x_max: i64,
    pub y_max: i64,
}

/// `FT_Matrix`: a 2x2 matrix of 16.16 values; `x' = xx*x + xy*y`,
/// `y' = yx*x + yy*y`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FixedMatrix {
    pub xx: i64,
    pub xy: i64,
    pub yx: i64,
    pub yy: i64,
}

impl FixedMatrix {
    pub const IDENTITY: Self = Self { xx: 0x10000, xy: 0, yx: 0, yy: 0x10000 };

    pub fn is_identity(&self) -> bool {
        *self == Self::IDENTITY
    }

    /// `FT_Vector_Transform`.
    pub fn apply(&self, v: Vector) -> Vector {
        Vector {
            x: mul_fix(v.x, self.xx).wrapping_add(mul_fix(v.y, self.xy)),
            y: mul_fix(v.x, self.yx).wrapping_add(mul_fix(v.y, self.yy)),
        }
    }
}

impl Default for FixedMatrix {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// `FT_CURVE_TAG`: what a point of an outline is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointTag {
    /// `FT_CURVE_TAG_ON`: a point on the curve.
    On,
    /// `FT_CURVE_TAG_CONIC`: the control point of a quadratic curve
    /// (TrueType). Two in a row have an on-curve point half way between them.
    Conic,
    /// `FT_CURVE_TAG_CUBIC`: one of the two control points of a cubic curve
    /// (PostScript).
    Cubic,
}

/// `FT_Orientation`: which way the filled contours of an outline turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    /// `FT_ORIENTATION_TRUETYPE`: clockwise contours are filled.
    TrueType,
    /// `FT_ORIENTATION_POSTSCRIPT`: counter-clockwise contours are filled.
    PostScript,
    /// `FT_ORIENTATION_NONE`: it cannot be told.
    None,
}

/// The receiver of `Outline::decompose`: `FT_Outline_Funcs`.
pub trait OutlineSink {
    fn move_to(&mut self, to: Vector);
    fn line_to(&mut self, to: Vector);
    fn conic_to(&mut self, control: Vector, to: Vector);
    fn cubic_to(&mut self, control1: Vector, control2: Vector, to: Vector);
}

/// One step of a decomposed outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Segment {
    MoveTo(Vector),
    LineTo(Vector),
    ConicTo(Vector, Vector),
    CubicTo(Vector, Vector, Vector),
}

impl OutlineSink for Vec<Segment> {
    fn move_to(&mut self, to: Vector) {
        self.push(Segment::MoveTo(to));
    }
    fn line_to(&mut self, to: Vector) {
        self.push(Segment::LineTo(to));
    }
    fn conic_to(&mut self, control: Vector, to: Vector) {
        self.push(Segment::ConicTo(control, to));
    }
    fn cubic_to(&mut self, control1: Vector, control2: Vector, to: Vector) {
        self.push(Segment::CubicTo(control1, control2, to));
    }
}

/// The outline is not one FreeType would walk: `FT_Err_Invalid_Outline`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidOutline;

/// `FT_Outline`: the points of a glyph. `contours[i]` is the index of the
/// last point of contour `i`; every contour is closed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outline {
    pub points: Vec<Vector>,
    pub tags: Vec<PointTag>,
    pub contours: Vec<usize>,
}

impl Outline {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// `FT_Outline_Get_CBox`: the box around all points, control points
    /// included. All zero for an outline without points.
    pub fn get_cbox(&self) -> BBox {
        let Some(first) = self.points.first() else {
            return BBox::default();
        };
        let mut b = BBox { x_min: first.x, y_min: first.y, x_max: first.x, y_max: first.y };
        for p in &self.points[1..] {
            b.x_min = b.x_min.min(p.x);
            b.x_max = b.x_max.max(p.x);
            b.y_min = b.y_min.min(p.y);
            b.y_max = b.y_max.max(p.y);
        }
        b
    }

    /// `FT_Outline_Transform`.
    pub fn transform(&mut self, matrix: &FixedMatrix) {
        for p in &mut self.points {
            *p = matrix.apply(*p);
        }
    }

    /// `FT_Outline_Translate`.
    pub fn translate(&mut self, dx: i64, dy: i64) {
        for p in &mut self.points {
            p.x = p.x.wrapping_add(dx);
            p.y = p.y.wrapping_add(dy);
        }
    }

    /// Scales every point by 16.16 factors, as the font drivers do after an
    /// unhinted load: `FT_MulFix` on each coordinate.
    pub fn scale(&mut self, x_scale: i64, y_scale: i64) {
        for p in &mut self.points {
            p.x = mul_fix(p.x, x_scale);
            p.y = mul_fix(p.y, y_scale);
        }
    }

    /// `FT_Outline_Get_Orientation`: the sign of the area of the polygon
    /// through all points.
    pub fn get_orientation(&self) -> Orientation {
        if self.points.is_empty() {
            return Orientation::TrueType;
        }
        let cbox = self.get_cbox();
        // Collapsed outlines.
        if cbox.x_min == cbox.x_max || cbox.y_min == cbox.y_max {
            return Orientation::None;
        }
        // Reject large outlines.
        if cbox.x_min < -0x100_0000 || cbox.y_min < -0x100_0000 || cbox.x_max > 0x100_0000 || cbox.y_max > 0x100_0000 {
            return Orientation::None;
        }
        let msb = |v: u32| if v == 0 { 0 } else { 31 - v.leading_zeros() as i32 };
        let xshift = (msb((cbox.x_max.abs() | cbox.x_min.abs()) as u32) - 14).max(0);
        let yshift = (msb((cbox.y_max - cbox.y_min) as u32) - 14).max(0);

        let mut area: i64 = 0;
        let mut first = 0usize;
        for &last in &self.contours {
            let Some(pl) = self.points.get(last) else {
                break;
            };
            let mut prev = Vector::new(pl.x >> xshift, pl.y >> yshift);
            for n in first..=last {
                let Some(p) = self.points.get(n) else {
                    break;
                };
                let cur = Vector::new(p.x >> xshift, p.y >> yshift);
                area = area.wrapping_add((cur.y - prev.y).wrapping_mul(cur.x + prev.x));
                prev = cur;
            }
            first = last + 1;
        }
        if area > 0 {
            Orientation::PostScript
        } else if area < 0 {
            Orientation::TrueType
        } else {
            Orientation::None
        }
    }

    /// `FT_Outline_Embolden`: `embolden_xy` with the same strength both ways.
    pub fn embolden(&mut self, strength: i64) -> Result<(), InvalidOutline> {
        self.embolden_xy(strength, strength)
    }

    /// `FT_Outline_EmboldenXY`: moves every point outwards along the bisector
    /// of its corner, so that the glyph grows by `xstrength` and `ystrength`
    /// in all (in the unit of the points). Its box stays anchored at the
    /// lower left: the outline grows to the right and upwards.
    pub fn embolden_xy(&mut self, xstrength: i64, ystrength: i64) -> Result<(), InvalidOutline> {
        let xstrength = xstrength / 2;
        let ystrength = ystrength / 2;
        if xstrength == 0 && ystrength == 0 {
            return Ok(());
        }

        let orientation = self.get_orientation();
        if orientation == Orientation::None {
            return if self.contours.is_empty() { Ok(()) } else { Err(InvalidOutline) };
        }

        let n_points = self.points.len();
        let mut first = 0usize;
        for c in 0..self.contours.len() {
            let last = self.contours[c];
            if last >= n_points || last < first {
                // Not an outline FreeType could have built; leave the rest.
                break;
            }
            let points = &mut self.points;

            let mut in_ = Vector::default();
            let mut anchor = Vector::default();
            let mut l_in: i64 = 0;
            let mut l_anchor: i64 = 0;

            // Counter j cycles through the points; counter i advances only
            // when points are moved; anchor k marks the first moved point.
            let mut i = last;
            let mut j = first;
            let mut k: Option<usize> = None;
            while j != i && Some(i) != k {
                let out;
                let l_out;
                if Some(j) != k {
                    let mut o = Vector::new(points[j].x - points[i].x, points[j].y - points[i].y);
                    l_out = i64::from(vector_norm_len(&mut o.x, &mut o.y));
                    out = o;
                    if l_out == 0 {
                        j = if j < last { j + 1 } else { first };
                        continue;
                    }
                } else {
                    out = anchor;
                    l_out = l_anchor;
                }

                if l_in != 0 {
                    if k.is_none() {
                        k = Some(i);
                        anchor = in_;
                        l_anchor = l_in;
                    }

                    let mut d = mul_fix(in_.x, out.x) + mul_fix(in_.y, out.y);
                    let mut shift = Vector::default();

                    // Shift only if the turn is less than ~160 degrees.
                    if d > -0xF000 {
                        d += 0x10000;

                        // Shift components along the lateral bisector in the
                        // proper orientation.
                        shift.x = in_.y + out.y;
                        shift.y = in_.x + out.x;
                        if orientation == Orientation::TrueType {
                            shift.x = -shift.x;
                        } else {
                            shift.y = -shift.y;
                        }

                        // Restrict the shift magnitude to better handle
                        // collapsing segments.
                        let mut q = mul_fix(out.x, in_.y) - mul_fix(out.y, in_.x);
                        if orientation == Orientation::TrueType {
                            q = -q;
                        }
                        let l = l_in.min(l_out);

                        // Non-strict inequalities avoid divide-by-zero when
                        // q == l == 0.
                        shift.x = if mul_fix(xstrength, q) <= mul_fix(l, d) {
                            mul_div(shift.x, xstrength, d)
                        } else {
                            mul_div(shift.x, l, q)
                        };
                        shift.y = if mul_fix(ystrength, q) <= mul_fix(l, d) {
                            mul_div(shift.y, ystrength, d)
                        } else {
                            mul_div(shift.y, l, q)
                        };
                    }

                    while i != j {
                        points[i].x = points[i].x.wrapping_add(xstrength + shift.x);
                        points[i].y = points[i].y.wrapping_add(ystrength + shift.y);
                        i = if i < last { i + 1 } else { first };
                    }
                } else {
                    i = j;
                }

                in_ = out;
                l_in = l_out;
                j = if j < last { j + 1 } else { first };
            }

            first = last + 1;
        }
        Ok(())
    }

    /// `FT_Outline_Decompose`: walks the outline as moves, lines, quadratic
    /// and cubic curves. Every contour starts with a move and ends at its
    /// starting point; where it stopped on an invalid outline, what was sent
    /// to the sink stays.
    pub fn decompose(&self, sink: &mut dyn OutlineSink) -> Result<(), InvalidOutline> {
        let pt = |i: usize| self.points.get(i).copied().ok_or(InvalidOutline);
        let tag = |i: usize| self.tags.get(i).copied().ok_or(InvalidOutline);

        let mut next_first = 0usize;
        for &last in &self.contours {
            let first = next_first;
            if last < first {
                return Err(InvalidOutline);
            }
            next_first = last + 1;

            let mut limit = last;
            let mut v_start = pt(first)?;
            let v_last = pt(last)?;
            let mut v_control;

            // `point` is the index of the point last consumed; `None` stands
            // for the position before `first`.
            let mut point: Option<usize> = Some(first);
            match tag(first)? {
                // A contour cannot start with a cubic control point.
                PointTag::Cubic => return Err(InvalidOutline),
                PointTag::Conic => {
                    // The first point is a conic control.
                    if tag(last)? == PointTag::On {
                        // Start at the last point if it is on the curve.
                        v_start = v_last;
                        limit = limit.wrapping_sub(1);
                    } else {
                        // If both first and last points are conic, start at
                        // their middle.
                        v_start.x = (v_start.x + v_last.x) / 2;
                        v_start.y = (v_start.y + v_last.y) / 2;
                    }
                    point = None;
                }
                PointTag::On => {}
            }

            sink.move_to(v_start);

            // `limit` may have wrapped below `first` (a contour of a single
            // conic point whose last point is itself): compare as signed.
            let limit = if limit == usize::MAX { -1i64 } else { limit as i64 };
            let pos = |p: Option<usize>| p.map_or(first as i64 - 1, |v| v as i64);

            let mut closed = false;
            'contour: while pos(point) < limit {
                let p = (pos(point) + 1) as usize;
                point = Some(p);
                match tag(p)? {
                    PointTag::On => {
                        sink.line_to(pt(p)?);
                        continue;
                    }
                    PointTag::Conic => {
                        v_control = pt(p)?;
                        loop {
                            if pos(point) < limit {
                                let p = (pos(point) + 1) as usize;
                                point = Some(p);
                                let vec = pt(p)?;
                                match tag(p)? {
                                    PointTag::On => {
                                        sink.conic_to(v_control, vec);
                                        continue 'contour;
                                    }
                                    PointTag::Conic => {
                                        let v_middle =
                                            Vector::new((v_control.x + vec.x) / 2, (v_control.y + vec.y) / 2);
                                        sink.conic_to(v_control, v_middle);
                                        v_control = vec;
                                    }
                                    PointTag::Cubic => return Err(InvalidOutline),
                                }
                            } else {
                                sink.conic_to(v_control, v_start);
                                closed = true;
                                break 'contour;
                            }
                        }
                    }
                    PointTag::Cubic => {
                        if (p as i64) + 1 > limit || tag(p + 1)? != PointTag::Cubic {
                            return Err(InvalidOutline);
                        }
                        let vec1 = pt(p)?;
                        let vec2 = pt(p + 1)?;
                        point = Some(p + 2);
                        if (p as i64) + 2 <= limit {
                            sink.cubic_to(vec1, vec2, pt(p + 2)?);
                            continue;
                        }
                        sink.cubic_to(vec1, vec2, v_start);
                        closed = true;
                        break 'contour;
                    }
                }
            }

            if !closed {
                // Close the contour with a line segment.
                sink.line_to(v_start);
            }
        }
        Ok(())
    }

    /// The decomposition as a list; `None` where FreeType reports an invalid
    /// outline.
    pub fn segments(&self) -> Option<Vec<Segment>> {
        let mut out = Vec::new();
        self.decompose(&mut out).ok()?;
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> Outline {
        Outline {
            points: vec![Vector::new(0, 0), Vector::new(0, 100), Vector::new(100, 100), Vector::new(100, 0)],
            tags: vec![PointTag::On; 4],
            contours: vec![3],
        }
    }

    #[test]
    fn cbox_and_orientation() {
        let o = square();
        assert_eq!(o.get_cbox(), BBox { x_min: 0, y_min: 0, x_max: 100, y_max: 100 });
        // Clockwise with y up.
        assert_eq!(o.get_orientation(), Orientation::TrueType);
        let mut r = o.clone();
        r.points.reverse();
        assert_eq!(r.get_orientation(), Orientation::PostScript);
        assert_eq!(Outline::new().get_orientation(), Orientation::TrueType);
        assert_eq!(Outline::new().get_cbox(), BBox::default());
    }

    #[test]
    fn decompose_lines() {
        let segs = square().segments().unwrap();
        assert_eq!(
            segs,
            vec![
                Segment::MoveTo(Vector::new(0, 0)),
                Segment::LineTo(Vector::new(0, 100)),
                Segment::LineTo(Vector::new(100, 100)),
                Segment::LineTo(Vector::new(100, 0)),
                Segment::LineTo(Vector::new(0, 0)),
            ]
        );
    }

    #[test]
    fn decompose_conic_start_and_cubic() {
        // All conic: starts half way between first and last.
        let o = Outline {
            points: vec![Vector::new(0, 0), Vector::new(10, 0), Vector::new(10, 10), Vector::new(0, 10)],
            tags: vec![PointTag::Conic; 4],
            contours: vec![3],
        };
        let segs = o.segments().unwrap();
        assert_eq!(segs[0], Segment::MoveTo(Vector::new(0, 5)));
        assert_eq!(segs.len(), 5);
        assert_eq!(segs[4], Segment::ConicTo(Vector::new(0, 10), Vector::new(0, 5)));

        let o = Outline {
            points: vec![Vector::new(0, 0), Vector::new(1, 5), Vector::new(9, 5)],
            tags: vec![PointTag::On, PointTag::Cubic, PointTag::Cubic],
            contours: vec![2],
        };
        assert_eq!(
            o.segments().unwrap(),
            vec![
                Segment::MoveTo(Vector::new(0, 0)),
                Segment::CubicTo(Vector::new(1, 5), Vector::new(9, 5), Vector::new(0, 0)),
            ]
        );

        // A lone cubic control point is invalid.
        let o = Outline {
            points: vec![Vector::new(0, 0), Vector::new(1, 5), Vector::new(9, 5)],
            tags: vec![PointTag::On, PointTag::Cubic, PointTag::On],
            contours: vec![2],
        };
        assert!(o.segments().is_none());
    }

    #[test]
    fn embolden_grows_right_and_up() {
        let mut o = square();
        o.embolden(20).unwrap();
        let b = o.get_cbox();
        assert_eq!((b.x_min, b.y_min, b.x_max, b.y_max), (0, 0, 120, 120));
        // The same for the other orientation.
        let mut r = square();
        r.points.reverse();
        r.embolden(20).unwrap();
        let b = r.get_cbox();
        assert_eq!((b.x_min, b.y_min, b.x_max, b.y_max), (0, 0, 120, 120));
        // Strengths below two do nothing.
        let mut s = square();
        s.embolden(1).unwrap();
        assert_eq!(s, square());
    }

    #[test]
    fn broken_outlines_do_not_panic() {
        let o = Outline { points: vec![Vector::new(0, 0)], tags: vec![], contours: vec![5, 2] };
        assert!(o.segments().is_none());
        let mut o = Outline {
            points: vec![Vector::new(0, 0), Vector::new(5, 9), Vector::new(7, 1)],
            tags: vec![PointTag::On; 3],
            contours: vec![7],
        };
        let _ = o.embolden(64);
        let _ = o.get_orientation();
    }
}
