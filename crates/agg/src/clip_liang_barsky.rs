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
// Ported from PDFium: third_party/agg23/agg_clip_liang_barsky.h

use crate::basics::RectBase;

/// The coordinate types `clip_liang_barsky` is instantiated with: `int` by
/// the rasterizer and `float` by PDFium's GDI driver.
pub trait ClipCoord: Copy + PartialOrd {
    /// The conversion to `float` the original leaves to the compiler.
    fn to_f32(self) -> f32;
    /// `pdfium::saturated_cast<T>(float)`
    fn saturated_from_f32(v: f32) -> Self;
}

impl ClipCoord for i32 {
    fn to_f32(self) -> f32 {
        self as f32
    }

    fn saturated_from_f32(v: f32) -> Self {
        // `as` saturates and turns NaN into 0, as saturated_cast does.
        v as i32
    }
}

impl ClipCoord for f32 {
    fn to_f32(self) -> f32 {
        self
    }

    fn saturated_from_f32(v: f32) -> Self {
        v
    }
}

/// `pdfium::CheckedNumeric<float> v = a; v -= b;` and then `v.IsValid()` and
/// `v.ValueOrDefault(0)`: `None` where the result is not valid.
///
/// A `CheckedNumeric<float>` is valid while its value is finite. When `a` is
/// not, the subtraction is not done and leaves the value 0, which as a float
/// counts as valid again; so only a finite `a` with a difference that is not
/// finite is not valid. This cannot happen with `int` coordinates.
#[inline]
fn checked_float_sub(a: f32, b: f32) -> Option<f32> {
    if !a.is_finite() {
        return Some(0.0);
    }
    let difference = a - b;
    difference.is_finite().then_some(difference)
}

/// `clipping_flags`: which sides of the clip box the point is outside of.
#[inline]
pub fn clipping_flags<T: ClipCoord>(x: T, y: T, clip_box: &RectBase<T>) -> u32 {
    u32::from(x > clip_box.x2)
        | (u32::from(y > clip_box.y2) << 1)
        | (u32::from(x < clip_box.x1) << 2)
        | (u32::from(y < clip_box.y1) << 3)
}

/// `clip_liang_barsky`: clips the segment from (x1, y1) to (x2, y2) to the
/// clip box, writes the points to draw to instead to `x` and `y`, and returns
/// how many they are.
#[inline]
pub fn clip_liang_barsky<T: ClipCoord>(
    x1: T,
    y1: T,
    x2: T,
    y2: T,
    clip_box: &RectBase<T>,
    x: &mut [T; 4],
    y: &mut [T; 4],
) -> u32 {
    const NEARZERO: f32 = 1e-30;

    let Some(width) = checked_float_sub(x2.to_f32(), x1.to_f32()) else {
        return 0;
    };
    let Some(height) = checked_float_sub(y2.to_f32(), y1.to_f32()) else {
        return 0;
    };

    let mut deltax = width;
    let mut deltay = height;
    let mut np = 0usize;
    let mut put = |px: T, py: T| {
        // At most three points are produced; the arrays hold four.
        if let (Some(ox), Some(oy)) = (x.get_mut(np), y.get_mut(np)) {
            *ox = px;
            *oy = py;
        }
        np += 1;
    };

    if deltax == 0.0 {
        deltax = if x1 > clip_box.x1 {
            -NEARZERO
        } else {
            NEARZERO
        };
    }
    let (xin, xout);
    if deltax > 0.0 {
        xin = clip_box.x1.to_f32();
        xout = clip_box.x2.to_f32();
    } else {
        xin = clip_box.x2.to_f32();
        xout = clip_box.x1.to_f32();
    }
    let tinx = (xin - x1.to_f32()) / deltax;
    if deltay == 0.0 {
        deltay = if y1 > clip_box.y1 {
            -NEARZERO
        } else {
            NEARZERO
        };
    }
    let (yin, yout);
    if deltay > 0.0 {
        yin = clip_box.y1.to_f32();
        yout = clip_box.y2.to_f32();
    } else {
        yin = clip_box.y2.to_f32();
        yout = clip_box.y1.to_f32();
    }
    let tiny = (yin - y1.to_f32()) / deltay;
    let (tin1, tin2);
    if tinx < tiny {
        tin1 = tinx;
        tin2 = tiny;
    } else {
        tin1 = tiny;
        tin2 = tinx;
    }
    if tin1 <= 1.0 {
        if 0.0 < tin1 {
            put(T::saturated_from_f32(xin), T::saturated_from_f32(yin));
        }
        if tin2 <= 1.0 {
            let toutx = (xout - x1.to_f32()) / deltax;
            let touty = (yout - y1.to_f32()) / deltay;
            let tout1 = if toutx < touty { toutx } else { touty };
            if tin2 > 0.0 || tout1 > 0.0 {
                if tin2 <= tout1 {
                    if tin2 > 0.0 {
                        if tinx > tiny {
                            put(
                                T::saturated_from_f32(xin),
                                T::saturated_from_f32(y1.to_f32() + (deltay * tinx)),
                            );
                        } else {
                            put(
                                T::saturated_from_f32(x1.to_f32() + (deltax * tiny)),
                                T::saturated_from_f32(yin),
                            );
                        }
                    }
                    if tout1 < 1.0 {
                        if toutx < touty {
                            put(
                                T::saturated_from_f32(xout),
                                T::saturated_from_f32(y1.to_f32() + (deltay * toutx)),
                            );
                        } else {
                            put(
                                T::saturated_from_f32(x1.to_f32() + (deltax * touty)),
                                T::saturated_from_f32(yout),
                            );
                        }
                    } else {
                        put(x2, y2);
                    }
                } else if tinx > tiny {
                    put(T::saturated_from_f32(xin), T::saturated_from_f32(yout));
                } else {
                    put(T::saturated_from_f32(xout), T::saturated_from_f32(yin));
                }
            }
        }
    }
    np as u32
}
