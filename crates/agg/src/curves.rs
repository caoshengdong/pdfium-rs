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
// Ported from PDFium: third_party/agg23/agg_curves.h, agg_curves.cpp

use crate::array::PodDeque;
use crate::basics::{
    PATH_CMD_LINE_TO, PATH_CMD_MOVE_TO, PATH_CMD_STOP, PATH_FLAGS_JR, PointType, VertexSource,
};

/// `curve_collinearity_epsilon`
const CURVE_COLLINEARITY_EPSILON: f32 = 1e-30;

/// `curve_recursion_limit`
const CURVE_RECURSION_LIMIT: u32 = 16;

/// `curve4_points`: the four control points of a cubic curve, x and y in turn.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Curve4Points {
    pub cp: [f32; 8],
}

impl Curve4Points {
    /// `curve4_points::curve4_points`
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        x3: f32,
        y3: f32,
        x4: f32,
        y4: f32,
    ) -> Self {
        Self {
            cp: [x1, y1, x2, y2, x3, y3, x4, y4],
        }
    }

    /// `curve4_points::init`
    #[allow(clippy::too_many_arguments)]
    pub fn init(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x3: f32, y3: f32, x4: f32, y4: f32) {
        self.cp = [x1, y1, x2, y2, x3, y3, x4, y4];
    }
}

impl core::ops::Index<usize> for Curve4Points {
    type Output = f32;

    fn index(&self, i: usize) -> &f32 {
        &self.cp[i]
    }
}

impl core::ops::IndexMut<usize> for Curve4Points {
    fn index_mut(&mut self, i: usize) -> &mut f32 {
        &mut self.cp[i]
    }
}

/// `curve4_div`: a cubic curve flattened by recursive subdivision.
#[derive(Debug, Clone)]
pub struct Curve4Div {
    distance_tolerance_square: f32,
    distance_tolerance_manhattan: f32,
    count: u32,
    points: PodDeque<PointType>,
}

impl Default for Curve4Div {
    fn default() -> Self {
        Self::new()
    }
}

impl Curve4Div {
    /// `curve4_div::curve4_div()`
    pub const fn new() -> Self {
        Self {
            // Not initialized by the original until `init`.
            distance_tolerance_square: 0.0,
            distance_tolerance_manhattan: 0.0,
            count: 0,
            points: PodDeque::new(),
        }
    }

    /// `curve4_div::curve4_div(x1, y1, x2, y2, x3, y3, x4, y4)`
    #[allow(clippy::too_many_arguments)]
    pub fn from_points(
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        x3: f32,
        y3: f32,
        x4: f32,
        y4: f32,
    ) -> Self {
        let mut c = Self::new();
        c.init(x1, y1, x2, y2, x3, y3, x4, y4);
        c
    }

    /// `curve4_div::curve4_div(const curve4_points&)`
    pub fn from_curve4_points(cp: &Curve4Points) -> Self {
        let mut c = Self::new();
        c.init_points(cp);
        c
    }

    /// `curve4_div::reset`
    pub fn reset(&mut self) {
        self.points.remove_all();
        self.count = 0;
    }

    /// `curve4_div::init(x1, y1, x2, y2, x3, y3, x4, y4)`
    #[allow(clippy::too_many_arguments)]
    pub fn init(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x3: f32, y3: f32, x4: f32, y4: f32) {
        self.points.remove_all();
        self.distance_tolerance_square = 1.0 / 4.0;
        self.distance_tolerance_manhattan = 1.0 * 4.0;
        self.bezier(x1, y1, x2, y2, x3, y3, x4, y4);
        self.count = 0;
    }

    /// `curve4_div::init(const curve4_points&)`
    pub fn init_points(&mut self, cp: &Curve4Points) {
        let c = &cp.cp;
        self.init(c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]);
    }

    /// The points of the flattened curve, with `path_flags_jr` in the flag of
    /// those that subdivision made.
    pub fn points(&self) -> &PodDeque<PointType> {
        &self.points
    }

    /// `curve4_div::bezier`
    #[allow(clippy::too_many_arguments)]
    fn bezier(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x3: f32, y3: f32, x4: f32, y4: f32) {
        self.points.add(PointType::new(x1, y1, 0));
        self.recursive_bezier(x1, y1, x2, y2, x3, y3, x4, y4, 0);
        self.points.add(PointType::new(x4, y4, 0));
    }

    /// `curve4_div::recursive_bezier`
    #[allow(clippy::too_many_arguments)]
    fn recursive_bezier(
        &mut self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        x3: f32,
        y3: f32,
        x4: f32,
        y4: f32,
        level: u32,
    ) {
        if level > CURVE_RECURSION_LIMIT {
            return;
        }
        let x12 = (x1 + x2) / 2.0;
        let y12 = (y1 + y2) / 2.0;
        let x23 = (x2 + x3) / 2.0;
        let y23 = (y2 + y3) / 2.0;
        let x34 = (x3 + x4) / 2.0;
        let y34 = (y3 + y4) / 2.0;
        let x123 = (x12 + x23) / 2.0;
        let y123 = (y12 + y23) / 2.0;
        let x234 = (x23 + x34) / 2.0;
        let y234 = (y23 + y34) / 2.0;
        let x1234 = (x123 + x234) / 2.0;
        let y1234 = (y123 + y234) / 2.0;
        let dx = x4 - x1;
        let dy = y4 - y1;
        let d2 = (((x2 - x4) * dy) - ((y2 - y4) * dx)).abs();
        let d3 = (((x3 - x4) * dy) - ((y3 - y4) * dx)).abs();
        match (i32::from(d2 > CURVE_COLLINEARITY_EPSILON) << 1)
            + i32::from(d3 > CURVE_COLLINEARITY_EPSILON)
        {
            0 => {
                if (x1 + x3 - x2 - x2).abs()
                    + (y1 + y3 - y2 - y2).abs()
                    + (x2 + x4 - x3 - x3).abs()
                    + (y2 + y4 - y3 - y3).abs()
                    <= self.distance_tolerance_manhattan
                {
                    self.points.add(PointType::new(x1234, y1234, PATH_FLAGS_JR));
                    return;
                }
            }
            1 => {
                if (d3 * d3) <= (self.distance_tolerance_square * ((dx * dx) + (dy * dy))) {
                    self.points.add(PointType::new(x23, y23, PATH_FLAGS_JR));
                    return;
                }
            }
            2 => {
                if (d2 * d2) <= (self.distance_tolerance_square * ((dx * dx) + (dy * dy))) {
                    self.points.add(PointType::new(x23, y23, PATH_FLAGS_JR));
                    return;
                }
            }
            _ => {
                if ((d2 + d3) * (d2 + d3))
                    <= (self.distance_tolerance_square * ((dx * dx) + (dy * dy)))
                {
                    self.points.add(PointType::new(x23, y23, PATH_FLAGS_JR));
                    return;
                }
            }
        }
        self.recursive_bezier(x1, y1, x12, y12, x123, y123, x1234, y1234, level + 1);
        self.recursive_bezier(x1234, y1234, x234, y234, x34, y34, x4, y4, level + 1);
    }
}

impl VertexSource for Curve4Div {
    /// `curve4_div::rewind`
    fn rewind(&mut self, _path_id: u32) {
        self.count = 0;
    }

    /// `curve4_div::vertex`
    fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32 {
        if self.count >= self.points.size() {
            return PATH_CMD_STOP;
        }
        let p = self.points.value_at(self.count);
        self.count += 1;
        *x = p.x;
        *y = p.y;
        if self.count == 1 {
            PATH_CMD_MOVE_TO
        } else {
            PATH_CMD_LINE_TO
        }
    }
}

/// `curve4`: the cubic curve as a vertex source.
#[derive(Debug, Clone, Default)]
pub struct Curve4 {
    curve_div: Curve4Div,
}

impl Curve4 {
    /// `curve4::curve4()`
    pub const fn new() -> Self {
        Self {
            curve_div: Curve4Div::new(),
        }
    }

    /// `curve4::curve4(x1, y1, x2, y2, x3, y3, x4, y4)`
    #[allow(clippy::too_many_arguments)]
    pub fn from_points(
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        x3: f32,
        y3: f32,
        x4: f32,
        y4: f32,
    ) -> Self {
        let mut c = Self::new();
        c.init(x1, y1, x2, y2, x3, y3, x4, y4);
        c
    }

    /// `curve4::curve4(const curve4_points&)`
    pub fn from_curve4_points(cp: &Curve4Points) -> Self {
        let mut c = Self::new();
        c.init_points(cp);
        c
    }

    /// `curve4::reset`
    pub fn reset(&mut self) {
        self.curve_div.reset();
    }

    /// `curve4::init(x1, y1, x2, y2, x3, y3, x4, y4)`
    #[allow(clippy::too_many_arguments)]
    pub fn init(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x3: f32, y3: f32, x4: f32, y4: f32) {
        self.curve_div.init(x1, y1, x2, y2, x3, y3, x4, y4);
    }

    /// `curve4::init(const curve4_points&)`
    pub fn init_points(&mut self, cp: &Curve4Points) {
        self.curve_div.init_points(cp);
    }
}

impl VertexSource for Curve4 {
    /// `curve4::rewind`
    fn rewind(&mut self, path_id: u32) {
        self.curve_div.rewind(path_id);
    }

    /// `curve4::vertex`
    fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32 {
        self.curve_div.vertex(x, y)
    }
}
