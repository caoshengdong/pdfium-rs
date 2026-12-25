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
// Ported from PDFium: third_party/agg23/agg_math_stroke.h

use crate::array::PodDeque;
use crate::basics::{FXSYS_PI, PointType};
use crate::math::{calc_distance, calc_intersection, calc_point_location};
use crate::vertex_sequence::VertexDist;

/// `line_cap_e`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineCap {
    /// `butt_cap`
    #[default]
    Butt,
    /// `square_cap`
    Square,
    /// `round_cap`
    Round,
}

/// `line_join_e`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineJoin {
    /// `miter_join`
    #[default]
    Miter = 0,
    /// `miter_join_revert`
    MiterRevert = 1,
    /// `miter_join_round`
    MiterRound = 4,
    /// `round_join`
    Round = 2,
    /// `bevel_join`
    Bevel = 3,
}

/// `inner_join_e`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InnerJoin {
    /// `inner_bevel`
    Bevel,
    /// `inner_miter`
    #[default]
    Miter,
    /// `inner_jag`
    Jag,
    /// `inner_round`
    Round,
}

/// `stroke_theta`
pub const STROKE_THETA: f32 = 1.0 / 1000.0;

/// The `VertexConsumer` concept of the stroke functions: a container whose
/// `value_type` is made of an x and a y.
pub trait VertexConsumer {
    /// `remove_all`
    fn remove_all(&mut self);
    /// `add(coord_type(x, y))`
    fn add_xy(&mut self, x: f32, y: f32);
}

impl<const S: u32> VertexConsumer for PodDeque<PointType, S> {
    fn remove_all(&mut self) {
        PodDeque::remove_all(self);
    }

    fn add_xy(&mut self, x: f32, y: f32) {
        self.add(PointType::new(x, y, 0));
    }
}

/// `stroke_calc_arc`
///
/// This and the round cap of [`stroke_calc_cap`] are the only places of AGG
/// that call the math library (`atan2f`, `acosf`, `cosf`, `sinf`), so their
/// last bits are those of the library of the system, as in PDFium. On macOS
/// an optimized build, of the C++ and of this, makes one call of the sine and
/// the cosine of an angle, which now and then differs in the last bit from
/// the two calls an unoptimized build makes.
#[allow(clippy::too_many_arguments)]
pub fn stroke_calc_arc<VC: VertexConsumer>(
    out_vertices: &mut VC,
    x: f32,
    y: f32,
    dx1: f32,
    dy1: f32,
    dx2: f32,
    dy2: f32,
    width: f32,
    approximation_scale: f32,
) {
    let mut width = width;
    let mut a1 = dy1.atan2(dx1);
    let mut a2 = dy2.atan2(dx2);
    let mut da = a1 - a2;
    let ccw = da > 0.0 && da < FXSYS_PI;
    if width < 0.0 {
        width = -width;
    }
    da = (width / (width + ((1.0f32 / 8.0) / approximation_scale))).acos() * 2.0;
    out_vertices.add_xy(x + dx1, y + dy1);
    if da > 0.0 {
        if !ccw {
            if a1 > a2 {
                a2 += 2.0 * FXSYS_PI;
            }
            a2 -= da / 4.0;
            a1 += da;
            while a1 < a2 {
                out_vertices.add_xy(x + (width * a1.cos()), y + (width * a1.sin()));
                a1 += da;
            }
        } else {
            if a1 < a2 {
                a2 -= 2.0 * FXSYS_PI;
            }
            a2 += da / 4.0;
            a1 -= da;
            while a1 > a2 {
                out_vertices.add_xy(x + (width * a1.cos()), y + (width * a1.sin()));
                a1 -= da;
            }
        }
    }
    out_vertices.add_xy(x + dx2, y + dy2);
}

/// `stroke_calc_miter`
#[allow(clippy::too_many_arguments)]
pub fn stroke_calc_miter<VC: VertexConsumer>(
    out_vertices: &mut VC,
    v0: &VertexDist,
    v1: &VertexDist,
    v2: &VertexDist,
    dx1: f32,
    dy1: f32,
    dx2: f32,
    dy2: f32,
    width: f32,
    line_join: LineJoin,
    miter_limit: f32,
    approximation_scale: f32,
) {
    let mut miter_limit_exceeded = true;
    if let Some((xi, yi)) = calc_intersection(
        v0.x + dx1,
        v0.y - dy1,
        v1.x + dx1,
        v1.y - dy1,
        v1.x + dx2,
        v1.y - dy2,
        v2.x + dx2,
        v2.y - dy2,
    ) {
        let d1 = calc_distance(v1.x, v1.y, xi, yi);
        let lim = width * miter_limit;
        if d1 <= lim {
            out_vertices.add_xy(xi, yi);
            miter_limit_exceeded = false;
        }
    } else {
        let x2 = v1.x + dx1;
        let y2 = v1.y - dy1;
        if ((((x2 - v0.x) * dy1) - ((v0.y - y2) * dx1)) < 0.0)
            != ((((x2 - v2.x) * dy1) - ((v2.y - y2) * dx1)) < 0.0)
        {
            out_vertices.add_xy(v1.x + dx1, v1.y - dy1);
            miter_limit_exceeded = false;
        }
    }
    if miter_limit_exceeded {
        match line_join {
            LineJoin::MiterRevert => {
                out_vertices.add_xy(v1.x + dx1, v1.y - dy1);
                out_vertices.add_xy(v1.x + dx2, v1.y - dy2);
            }
            LineJoin::MiterRound => {
                stroke_calc_arc(
                    out_vertices,
                    v1.x,
                    v1.y,
                    dx1,
                    -dy1,
                    dx2,
                    -dy2,
                    width,
                    approximation_scale,
                );
            }
            _ => {
                out_vertices.add_xy(
                    v1.x + dx1 + (dy1 * miter_limit),
                    v1.y - dy1 + (dx1 * miter_limit),
                );
                out_vertices.add_xy(
                    v1.x + dx2 - (dy2 * miter_limit),
                    v1.y - dy2 - (dx2 * miter_limit),
                );
            }
        }
    }
}

/// `stroke_calc_cap`
pub fn stroke_calc_cap<VC: VertexConsumer>(
    out_vertices: &mut VC,
    v0: &VertexDist,
    v1: &VertexDist,
    len: f32,
    line_cap: LineCap,
    width: f32,
    approximation_scale: f32,
) {
    out_vertices.remove_all();
    let mut dx1 = (v1.y - v0.y) / len;
    let mut dy1 = (v1.x - v0.x) / len;
    let mut dx2 = 0.0;
    let mut dy2 = 0.0;
    dx1 *= width;
    dy1 *= width;
    if line_cap != LineCap::Round {
        if line_cap == LineCap::Square {
            dx2 = dy1;
            dy2 = dx1;
        }
        out_vertices.add_xy(v0.x - dx1 - dx2, v0.y + dy1 - dy2);
        out_vertices.add_xy(v0.x + dx1 - dx2, v0.y - dy1 - dy2);
    } else {
        let mut a1 = dy1.atan2(-dx1);
        let mut a2 = a1 + FXSYS_PI;
        let mut da = (width / (width + ((1.0f32 / 8.0) / approximation_scale))).acos() * 2.0;
        if da < STROKE_THETA {
            da = STROKE_THETA;
        }
        out_vertices.add_xy(v0.x - dx1, v0.y + dy1);
        a1 += da;
        a2 -= da / 4.0;
        while a1 < a2 {
            out_vertices.add_xy(v0.x + (width * a1.cos()), v0.y + (width * a1.sin()));
            a1 += da;
        }
        out_vertices.add_xy(v0.x + dx1, v0.y - dy1);
    }
}

/// `stroke_calc_join`
#[allow(clippy::too_many_arguments)]
pub fn stroke_calc_join<VC: VertexConsumer>(
    out_vertices: &mut VC,
    v0: &VertexDist,
    v1: &VertexDist,
    v2: &VertexDist,
    len1: f32,
    len2: f32,
    width: f32,
    line_join: LineJoin,
    inner_join: InnerJoin,
    miter_limit: f32,
    inner_miter_limit: f32,
    approximation_scale: f32,
) {
    let dx1 = width * (v1.y - v0.y) / len1;
    let dy1 = width * (v1.x - v0.x) / len1;
    let dx2 = width * (v2.y - v1.y) / len2;
    let dy2 = width * (v2.x - v1.x) / len2;
    out_vertices.remove_all();
    if calc_point_location(v0.x, v0.y, v1.x, v1.y, v2.x, v2.y) > 0.0 {
        match inner_join {
            InnerJoin::Miter => {
                stroke_calc_miter(
                    out_vertices,
                    v0,
                    v1,
                    v2,
                    dx1,
                    dy1,
                    dx2,
                    dy2,
                    width,
                    LineJoin::MiterRevert,
                    inner_miter_limit,
                    1.0,
                );
            }
            InnerJoin::Jag | InnerJoin::Round => {
                let d = (dx1 - dx2) * (dx1 - dx2) + (dy1 - dy2) * (dy1 - dy2);
                if d < len1 * len1 && d < len2 * len2 {
                    stroke_calc_miter(
                        out_vertices,
                        v0,
                        v1,
                        v2,
                        dx1,
                        dy1,
                        dx2,
                        dy2,
                        width,
                        LineJoin::MiterRevert,
                        inner_miter_limit,
                        1.0,
                    );
                } else if inner_join == InnerJoin::Jag {
                    out_vertices.add_xy(v1.x + dx1, v1.y - dy1);
                    out_vertices.add_xy(v1.x, v1.y);
                    out_vertices.add_xy(v1.x + dx2, v1.y - dy2);
                } else {
                    out_vertices.add_xy(v1.x + dx1, v1.y - dy1);
                    out_vertices.add_xy(v1.x, v1.y);
                    stroke_calc_arc(
                        out_vertices,
                        v1.x,
                        v1.y,
                        dx2,
                        -dy2,
                        dx1,
                        -dy1,
                        width,
                        approximation_scale,
                    );
                    out_vertices.add_xy(v1.x, v1.y);
                    out_vertices.add_xy(v1.x + dx2, v1.y - dy2);
                }
            }
            InnerJoin::Bevel => {
                out_vertices.add_xy(v1.x + dx1, v1.y - dy1);
                out_vertices.add_xy(v1.x + dx2, v1.y - dy2);
            }
        }
    } else {
        match line_join {
            LineJoin::Miter | LineJoin::MiterRevert | LineJoin::MiterRound => {
                stroke_calc_miter(
                    out_vertices,
                    v0,
                    v1,
                    v2,
                    dx1,
                    dy1,
                    dx2,
                    dy2,
                    width,
                    line_join,
                    miter_limit,
                    approximation_scale,
                );
            }
            LineJoin::Round => {
                stroke_calc_arc(
                    out_vertices,
                    v1.x,
                    v1.y,
                    dx1,
                    -dy1,
                    dx2,
                    -dy2,
                    width,
                    approximation_scale,
                );
            }
            LineJoin::Bevel => {
                out_vertices.add_xy(v1.x + dx1, v1.y - dy1);
                out_vertices.add_xy(v1.x + dx2, v1.y - dy2);
            }
        }
    }
}
