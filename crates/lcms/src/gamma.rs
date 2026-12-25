//---------------------------------------------------------------------------------
//
//  Little Color Management System
//  Copyright (c) 1998-2026 Marti Maria Saguer
//
// Permission is hereby granted, free of charge, to any person obtaining
// a copy of this software and associated documentation files (the "Software"),
// to deal in the Software without restriction, including without limitation
// the rights to use, copy, modify, merge, publish, distribute, sublicense,
// and/or sell copies of the Software, and to permit persons to whom the Software
// is furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
// EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
// THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE
// LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
// OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION
// WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
//
//---------------------------------------------------------------------------------
//
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmsgamma.c

//! Tone curves.

use crate::intrp::{lin_lerp_1d, lin_lerp_1d_float};
use crate::mtrx::MATRIX_DET_TOLERANCE;
use crate::plugin::quick_saturate_word;

/// `MINUS_INF`
pub(crate) const MINUS_INF: f32 = -1E22;
/// `PLUS_INF`
pub(crate) const PLUS_INF: f32 = 1E22;

/// `cmsCurveSegment`: a piece of a curve, for `x0 < x <= x1`.
#[derive(Debug, Clone)]
pub(crate) struct CurveSegment {
    pub(crate) x0: f32,
    pub(crate) x1: f32,
    /// The kind of formula, negative for the inverse of one; 0 for a sampled
    /// segment.
    pub(crate) kind: i32,
    pub(crate) params: [f64; 10],
    /// The samples of a segment of kind 0.
    pub(crate) sampled_points: Vec<f32>,
}

/// `cmsToneCurve`
#[derive(Debug, Clone)]
pub(crate) struct ToneCurve {
    /// Empty for a curve that is only a table of 16 bits.
    pub(crate) segments: Vec<CurveSegment>,
    /// A representation of the whole curve in limited precision. Never empty.
    pub(crate) table16: Vec<u16>,
}

/// `DefaultCurves.ParameterCount`, for the kinds Little CMS can be made to use
/// here: the five of ICC's `parametricCurveType`, the three of its
/// `segmentedCurveType`, and the inverse of the curve of sRGB.
fn parameter_count(kind: i32) -> Option<usize> {
    match kind {
        1 => Some(1),
        2 => Some(3),
        3 => Some(4),
        4 | -4 => Some(5),
        5 => Some(7),
        6 => Some(4),
        7 | 8 => Some(5),
        _ => None,
    }
}

/// `DefaultEvalParametricFn`
fn eval_parametric_fn(kind: i32, params: &[f64; 10], r: f64) -> f64 {
    match kind {
        // X = Y ^ Gamma
        1 => {
            if r < 0.0 {
                if (params[0] - 1.0).abs() < MATRIX_DET_TOLERANCE {
                    r
                } else {
                    0.0
                }
            } else {
                r.powf(params[0])
            }
        }

        // CIE 122-1966
        // Y = (aX + b)^Gamma  | X >= -b/a
        // Y = 0               | else
        2 => {
            if params[1].abs() < MATRIX_DET_TOLERANCE {
                return 0.0;
            }
            let disc = -params[2] / params[1];
            if r >= disc {
                let e = params[1] * r + params[2];
                if e > 0.0 { e.powf(params[0]) } else { 0.0 }
            } else {
                0.0
            }
        }

        // IEC 61966-3
        // Y = (aX + b)^Gamma + c | X <= -b/a
        // Y = c                  | else
        3 => {
            if params[1].abs() < MATRIX_DET_TOLERANCE {
                return 0.0;
            }
            let mut disc = -params[2] / params[1];
            if disc < 0.0 {
                disc = 0.0;
            }
            if r >= disc {
                let e = params[1] * r + params[2];
                if e > 0.0 {
                    e.powf(params[0]) + params[3]
                } else {
                    0.0
                }
            } else {
                params[3]
            }
        }

        // IEC 61966-2.1 (sRGB)
        // Y = (aX + b)^Gamma | X >= d
        // Y = cX             | X < d
        4 => {
            if r >= params[4] {
                let e = params[1] * r + params[2];
                if e > 0.0 { e.powf(params[0]) } else { 0.0 }
            } else {
                r * params[3]
            }
        }

        // Type 4 reversed
        // X=((Y^1/g-b)/a)    | Y >= (ad+b)^g
        // X=Y/c              | Y< (ad+b)^g
        -4 => {
            let e = params[1] * params[4] + params[2];
            let disc = if e < 0.0 { 0.0 } else { e.powf(params[0]) };
            if r >= disc {
                if params[0].abs() < MATRIX_DET_TOLERANCE || params[1].abs() < MATRIX_DET_TOLERANCE
                {
                    0.0
                } else {
                    (r.powf(1.0 / params[0]) - params[2]) / params[1]
                }
            } else if params[3].abs() < MATRIX_DET_TOLERANCE {
                0.0
            } else {
                r / params[3]
            }
        }

        // Y = (aX + b)^Gamma + e | X >= d
        // Y = cX + f             | X < d
        5 => {
            if r >= params[4] {
                let e = params[1] * r + params[2];
                if e > 0.0 {
                    e.powf(params[0]) + params[5]
                } else {
                    params[5]
                }
            } else {
                r * params[3] + params[6]
            }
        }

        // Types 6,7,8 comes from segmented curves as described in
        // ICCSpecRevision_02_11_06_Float.pdf
        // Type 6 is basically identical to type 5 without d
        // Y = (a * X + b) ^ Gamma + c
        6 => {
            let e = params[1] * r + params[2];
            // On gamma 1.0, don't clamp
            if params[0] == 1.0 {
                e + params[3]
            } else if e < 0.0 {
                params[3]
            } else {
                e.powf(params[0]) + params[3]
            }
        }

        // Y = a * log (b * X^Gamma + c) + d
        7 => {
            let e = params[2] * r.powf(params[0]) + params[3];
            if e <= 0.0 {
                params[4]
            } else {
                params[1] * e.log10() + params[4]
            }
        }

        // Y = a * b^(c*X+d) + e
        8 => params[0] * params[1].powf(params[2] * r + params[3]) + params[4],

        // Unsupported parametric curve. Should never reach here
        _ => 0.0,
    }
}

impl ToneCurve {
    /// `cmsBuildTabulatedToneCurve16`: a curve that is only a table.
    pub(crate) fn build_tabulated16(values: Vec<u16>) -> Option<ToneCurve> {
        if values.is_empty() || values.len() > 65530 {
            return None;
        }
        Some(ToneCurve {
            segments: Vec::new(),
            table16: values,
        })
    }

    /// `cmsBuildSegmentedToneCurve`
    pub(crate) fn build_segmented(segments: Vec<CurveSegment>) -> Option<ToneCurve> {
        // Optimization for identity curves, `EntriesByGamma`.
        let grid_points = match segments.as_slice() {
            [] => return None,
            [only] if only.kind == 1 && (only.params[0] - 1.0).abs() < 0.001 => 2,
            _ => 4096,
        };
        let mut curve = ToneCurve {
            segments,
            table16: Vec::new(),
        };

        // Once we have the floating point version, we can approximate a 16 bit
        // table of 4096 entries for performance reasons. This table would
        // normally not be used except on 8/16 bits transforms.
        curve.table16 = (0..grid_points)
            .map(|i| {
                let r = f64::from(i) / f64::from(grid_points - 1);
                quick_saturate_word(curve.eval_segmented_fn(r) * 65535.0)
            })
            .collect();
        Some(curve)
    }

    /// `cmsBuildParametricToneCurve`
    pub(crate) fn build_parametric(kind: i32, params: &[f64]) -> Option<ToneCurve> {
        let count = parameter_count(kind)?;
        let mut all = [0.0; 10];
        all[..count].copy_from_slice(params.get(..count)?);
        ToneCurve::build_segmented(vec![CurveSegment {
            x0: MINUS_INF,
            x1: PLUS_INF,
            kind,
            params: all,
            sampled_points: Vec::new(),
        }])
    }

    /// `cmsReverseToneCurve`, for the curve of sRGB only: the only profile
    /// used for output is the built-in one, whose curves are of kind 4 and are
    /// inverted analytically.
    pub(crate) fn reverse(&self) -> Option<ToneCurve> {
        match self.segments.as_slice() {
            [only] if only.kind == 4 => ToneCurve::build_parametric(-only.kind, &only.params),
            _ => None,
        }
    }

    /// `EvalSegmentedFn`: evaluates the segments for one value.
    fn eval_segmented_fn(&self, r: f64) -> f64 {
        for segment in self.segments.iter().rev() {
            // Check for domain
            if r > f64::from(segment.x0) && r <= f64::from(segment.x1) {
                let out = if segment.kind == 0 {
                    // Segment is sampled
                    let r1 = (r - f64::from(segment.x0)) as f32 / (segment.x1 - segment.x0);
                    f64::from(lin_lerp_1d_float(r1, &segment.sampled_points))
                } else {
                    eval_parametric_fn(segment.kind, &segment.params, r)
                };
                if out == f64::INFINITY {
                    return f64::from(PLUS_INF);
                }
                if out == f64::NEG_INFINITY {
                    return f64::from(MINUS_INF);
                }
                return out;
            }
        }
        f64::from(MINUS_INF)
    }

    /// `cmsEvalToneCurveFloat`
    pub(crate) fn eval_float(&self, v: f32) -> f32 {
        // Check for 16 bits table. If so, this is a limited-precision tone
        // curve.
        if self.segments.is_empty() {
            let input = quick_saturate_word(f64::from(v) * 65535.0);
            return (f64::from(self.eval16(input)) / 65535.0) as f32;
        }
        self.eval_segmented_fn(f64::from(v)) as f32
    }

    /// `cmsEvalToneCurve16`
    pub(crate) fn eval16(&self, v: u16) -> u16 {
        lin_lerp_1d(v, &self.table16)
    }

    /// `cmsIsToneCurveLinear`: whether the table is the identity in 12 bits.
    pub(crate) fn is_linear(&self) -> bool {
        let entries = self.table16.len();
        self.table16.iter().enumerate().all(|(i, value)| {
            let linear = quantize_val(i as f64, entries as u32);
            (i32::from(*value) - i32::from(linear)).abs() <= 0x0f
        })
    }
}

/// `_cmsQuantizeVal`: the 16-bit value of node `i` of `max_samples`.
pub(crate) fn quantize_val(i: f64, max_samples: u32) -> u16 {
    quick_saturate_word((i * 65535.) / f64::from(max_samples.wrapping_sub(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_gamma_has_two_entries() {
        let curve = ToneCurve::build_parametric(1, &[1.0]).unwrap();
        assert_eq!(curve.table16, [0, 0xffff]);
        assert!(curve.is_linear());
        assert_eq!(curve.eval16(0x1234), 0x1234);
        assert_eq!(curve.eval_float(-2.0), -2.0);
    }

    #[test]
    fn srgb_reverses() {
        let params = [2.4, 1. / 1.055, 0.055 / 1.055, 1. / 12.92, 0.04045];
        let curve = ToneCurve::build_parametric(4, &params).unwrap();
        let reverse = curve.reverse().unwrap();
        for i in 0..=100 {
            let v = i as f32 / 100.0;
            assert!((reverse.eval_float(curve.eval_float(v)) - v).abs() < 1e-5);
        }
        assert!(!curve.is_linear());
        assert!(
            ToneCurve::build_parametric(1, &[2.0])
                .unwrap()
                .reverse()
                .is_none()
        );
    }

    #[test]
    fn segments_are_searched_from_the_last() {
        let segment = |x0, x1, value| CurveSegment {
            x0,
            x1,
            kind: 6,
            params: [1.0, 0.0, 0.0, value, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            sampled_points: Vec::new(),
        };
        let curve = ToneCurve::build_segmented(vec![
            segment(MINUS_INF, 0.5, 0.25),
            segment(0.5, 0.75, 0.75),
        ])
        .unwrap();
        assert_eq!(curve.eval_float(0.5), 0.25);
        assert_eq!(curve.eval_float(0.6), 0.75);
        // No segment covers this.
        assert_eq!(curve.eval_float(0.9), MINUS_INF);
        assert_eq!(curve.table16[4095], 0);
        assert!(ToneCurve::build_segmented(Vec::new()).is_none());
    }

    #[test]
    fn table_limits() {
        assert!(ToneCurve::build_tabulated16(Vec::new()).is_none());
        assert!(ToneCurve::build_tabulated16(vec![0; 65531]).is_none());
        let one = ToneCurve::build_tabulated16(vec![7]).unwrap();
        assert_eq!(one.eval16(0x8000), 7);
    }
}
