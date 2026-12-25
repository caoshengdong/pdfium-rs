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
// Bessel function (besj) was adapted for use in AGG library by Andy Wilk
// Contact: castor.vulgaris@gmail.com
//----------------------------------------------------------------------------
//
// Ported from PDFium: third_party/agg23/agg_math.h

/// `intersection_epsilon`
pub const INTERSECTION_EPSILON: f32 = 1.0e-30;

/// `FXSYS_sqrt2` of core/fxcrt/fx_system.cpp: the length of the vector (a, b).
#[inline]
pub fn fxsys_sqrt2(a: f32, b: f32) -> f32 {
    (a * a + b * b).sqrt()
}

/// `calc_point_location`
#[inline]
pub fn calc_point_location(x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) -> f32 {
    ((x - x2) * (y2 - y1)) - ((y - y2) * (x2 - x1))
}

/// `calc_distance`
#[inline]
pub fn calc_distance(x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let dx = x2 - x1;
    let dy = y2 - y1;
    fxsys_sqrt2(dx, dy)
}

/// `calc_line_point_distance`
#[inline]
pub fn calc_line_point_distance(x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) -> f32 {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let d = fxsys_sqrt2(dx, dy);
    if d < INTERSECTION_EPSILON {
        return calc_distance(x1, y1, x, y);
    }
    ((x - x2) * dy / d) - ((y - y2) * dx / d)
}

/// `calc_intersection`: the point where the lines a-b and c-d meet, or `None`
/// where the original returns false and leaves its out-parameters alone.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn calc_intersection(
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    cx: f32,
    cy: f32,
    dx: f32,
    dy: f32,
) -> Option<(f32, f32)> {
    let num = ((ay - cy) * (dx - cx)) - ((ax - cx) * (dy - cy));
    let den = ((bx - ax) * (dy - cy)) - ((by - ay) * (dx - cx));
    if den.abs() < INTERSECTION_EPSILON {
        return None;
    }
    let x = ax + ((bx - ax) * num / den);
    let y = ay + ((by - ay) * num / den);
    Some((x, y))
}
