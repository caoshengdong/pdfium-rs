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
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmsopt.c

//! Optimization of pipelines. Most of it changes results, if only by rounding,
//! so what the original would do to a pipeline is done here too.
//!
//! Two of its optimizations are missing, `OptimizeByResampling` and
//! `OptimizeByComputingLinearization`: they do nothing for transforms whose
//! input format does not name its colour space (`PT_ANY`), which are the only
//! ones PDFium creates, other than those in floating point.

use std::rc::Rc;

use crate::gamma::ToneCurve;
use crate::intrp::MAX_CHANNELS;
use crate::lut::{Pipeline, Stage, StageData, StageSignature};
use crate::mtrx::Mat3;
use crate::plugin::{from_8_to_16, from_16_to_8, quick_saturate_word};

/// `_cmsPipelineEval16Fn` and its data: how a pipeline is evaluated in 16
/// bits.
#[derive(Debug, Clone)]
pub(crate) enum Eval16 {
    /// `_LUTeval16`: stage by stage.
    Default,
    /// `FastIdentity16`
    Identity,
    /// `FastEvaluateCurves8`, with `Curves16Data`: a table for each channel.
    Curves8(Rc<[[u16; 256]]>),
    /// `MatShaperEval16`
    MatShaper(Rc<MatShaper8Data>),
}

/// The input and output of a pipeline in 16 bits.
pub(crate) type Words = [u16; MAX_CHANNELS];

/// `DOUBLE_TO_1FIXED14`: numbers are operated in n.14 signed.
fn double_to_1fixed14(x: f64) -> i32 {
    (x * 16384.0 + 0.5).floor() as i32
}

/// The number of entries of the second tables of [`MatShaper8Data`].
const SHAPER2_ENTRIES: usize = 16385;

/// `MatShaper8Data`: optimization for matrix-shaper in 8 bits. Tables are
/// stored in 1.14 fixed.
#[derive(Debug)]
pub(crate) struct MatShaper8Data {
    /// From 0..255 to 1.14 (0.0...1.0)
    shaper1: [[i32; 256]; 3],
    /// n.14 to n.14 (needs a saturation after that)
    mat: [[i32; 3]; 3],
    off: [i32; 3],
    /// 1.14 to 0..255
    shaper2: [Box<[u16; SHAPER2_ENTRIES]>; 3],
}

/// `_FixedClamp`: clamps a fixed point integer to signed 28 bits to avoid
/// overflow in calculations.
fn fixed_clamp(n: i32) -> i32 {
    n.clamp(-268435456, 268435455)
}

impl MatShaper8Data {
    /// `SetMatShaper`
    fn new(
        curve1: &[Rc<ToneCurve>],
        mat: &Mat3,
        off: Option<&[f64]>,
        curve2: &[Rc<ToneCurve>],
    ) -> Option<MatShaper8Data> {
        let [r1, g1, b1] = curve1 else { return None };
        let [r2, g2, b2] = curve2 else { return None };
        let off = off.unwrap_or(&[0.0; 3]);
        Some(MatShaper8Data {
            shaper1: [r1, g1, b1].map(|curve| fill_first_shaper(curve)),
            mat: mat.0.map(|row| row.map(double_to_1fixed14)),
            off: [0, 1, 2].map(|i| double_to_1fixed14(off.get(i).copied().unwrap_or(0.0))),
            shaper2: [
                fill_second_shaper(r2)?,
                fill_second_shaper(g2)?,
                fill_second_shaper(b2)?,
            ],
        })
    }

    /// `MatShaperEval16`: a fast matrix-shaper evaluator for 8 bits.
    pub(crate) fn eval16(&self, input: &Words, output: &mut Words) {
        // Across first shaper, which also converts to 1.14 fixed point. In
        // this case (and only in this case!) the low bytes will do, since the
        // input is assured to come from a 8 bit number. (a << 8 | a)
        let r = i64::from(self.shaper1[0][usize::from(input[0] as u8)]);
        let g = i64::from(self.shaper1[1][usize::from(input[1] as u8)]);
        let b = i64::from(self.shaper1[2][usize::from(input[2] as u8)]);

        // Evaluate the matrix in 1.14 fixed point, `_MatShaperEvaluateRow`,
        // clip it to 0..1.0 range, and across second shaper
        for i in 0..3 {
            let mat = &self.mat[i];
            let row = i64::from(mat[0]) * r
                + i64::from(mat[1]) * g
                + i64::from(mat[2]) * b
                + i64::from(self.off[i])
                + 0x2000;
            let index = (row >> 14).clamp(0, SHAPER2_ENTRIES as i64 - 1);
            output[i] = self.shaper2[i][index as usize];
        }
    }
}

/// `FillFirstShaper`: a table that converts from 8 bits to 1.14 after applying
/// the curve, with the `_FixedClamp` that the original applies to each value
/// read from it.
fn fill_first_shaper(curve: &ToneCurve) -> [i32; 256] {
    let mut table = [0; 256];
    for (i, out) in table.iter_mut().enumerate() {
        let r = (i as f64 / 255.0) as f32;
        let y = curve.eval_float(r);
        *out = fixed_clamp(if y < 131072.0 {
            double_to_1fixed14(f64::from(y))
        } else {
            0x7fffffff
        });
    }
    table
}

/// `FillSecondShaper`: a table that converts from 1.14 (being 0x4000 the last
/// entry) to 8 bits after applying the curve.
fn fill_second_shaper(curve: &ToneCurve) -> Option<Box<[u16; SHAPER2_ENTRIES]>> {
    let table: Vec<u16> = (0..SHAPER2_ENTRIES)
        .map(|i| {
            let r = (i as f64 / 16384.0) as f32;
            let val = curve.eval_float(r).clamp(0.0, 1.0); // Val comes 0..1.0
            // Since the output has 8 bits, the resulting byte is computed here
            // and stored times 257.
            let w = quick_saturate_word(f64::from(val) * 65535.0);
            from_8_to_16(from_16_to_8(w))
        })
        .collect();
    table.into_boxed_slice().try_into().ok()
}

impl Pipeline {
    /// `cmsPipelineEval16`
    #[cfg(test)]
    pub(crate) fn eval16(&self, input: &Words, output: &mut Words) {
        match &self.eval16_fn {
            Eval16::Default => self.lut_eval16(input, output),
            Eval16::Identity => fast_identity16(self.input_channels, input, output),
            Eval16::Curves8(curves) => fast_evaluate_curves8(curves, input, output),
            Eval16::MatShaper(shaper) => shaper.eval16(input, output),
        }
    }

    /// `_Remove1Op`: removes all identities in chain.
    fn remove_1_op(&mut self, unary_op: StageSignature) -> bool {
        let before = self.elements.len();
        self.elements.retain(|stage| stage.implements != unary_op);
        self.elements.len() != before
    }

    /// `_Remove2Op`: same, but only if two adjacent elements are found.
    fn remove_2_op(&mut self, op1: StageSignature, op2: StageSignature) -> bool {
        let mut any_opt = false;
        let mut at = 0;
        while let Some([first, second]) = self.elements.get(at..at + 2) {
            if first.implements == op1 && second.implements == op2 {
                self.elements.drain(at..at + 2);
                any_opt = true;
            } else {
                at += 1;
            }
        }
        any_opt
    }

    /// `_MultiplyMatrix`: if two adjacent matrices are found, multiply them.
    /// Gives up at the first pair that has an offset or is not three by three.
    fn multiply_matrix(&mut self) -> bool {
        let mut any_opt = false;
        let mut at = 0;
        while let Some([first, second]) = self.elements.get(at..at + 2) {
            if first.implements != StageSignature::Matrix
                || second.implements != StageSignature::Matrix
            {
                at += 1;
                continue;
            }
            // Input offset and output offset should be zero to use this
            // optimization
            let (Some((m1, None)), Some((m2, None))) = (matrix3(first), matrix3(second)) else {
                return false;
            };
            // Multiply both matrices to get the result
            let res = m2.per(&m1);
            // Now what if the result is a plain identity?
            let stage = (!res.is_float_identity()).then(|| Stage::alloc_matrix3(&res, None));
            self.elements.splice(at..at + 2, stage);
            any_opt = true;
        }
        any_opt
    }

    /// `PreOptimize`: just gets rid of no-ops coming paired. Conversion from
    /// v2 to v4 followed by a v4 to v2 and vice-versa. The elements are then
    /// discarded.
    fn pre_optimize(&mut self) {
        use StageSignature::*;
        loop {
            // Every one of these is tried each time around.
            let mut opt = self.remove_1_op(Identity);
            for (op1, op2) in [
                (Xyz2Lab, Lab2Xyz),
                (Lab2Xyz, Xyz2Lab),
                (LabV4toV2, LabV2toV4),
                (LabV2toV4, LabV4toV2),
                (Lab2FloatPcs, FloatPcs2Lab),
                (Xyz2FloatPcs, FloatPcs2Xyz),
            ] {
                opt |= self.remove_2_op(op1, op2);
            }
            // Simplify matrix.
            opt |= self.multiply_matrix();
            if !opt {
                break;
            }
        }
    }

    /// `_cmsOptimizePipeline` with `cmsFLAGS_NOOPTIMIZE`, which keeps all
    /// precision, or for a transform in floating point.
    pub(crate) fn optimize_lossless(&mut self) {
        // Try to get rid of identities and trivial conversions.
        self.pre_optimize();
        // After removal do we end with an identity?
        if self.elements.is_empty() {
            self.eval16_fn = Eval16::Identity;
        }
    }

    /// `_cmsOptimizePipeline`, for an input of 8 bits and `channels` channels
    /// and an output of 8 bits and three. Returns whether the transform is
    /// better off without a cache (`cmsFLAGS_NOCACHE`).
    pub(crate) fn optimize_8bit(&mut self, channels: usize) -> bool {
        self.optimize_lossless();
        if self.elements.is_empty() {
            return false;
        }
        let optimized = match optimize_by_joining_curves(self) {
            Some(dest) => Some(dest),
            None if channels == 3 => optimize_matrix_shaper(self),
            None => None,
        };
        match optimized {
            Some((dest, no_cache)) => {
                *self = dest;
                no_cache
            }
            None => false,
        }
    }
}

/// `FastEvaluateCurves8`
pub(crate) fn fast_evaluate_curves8(curves: &[[u16; 256]], input: &Words, output: &mut Words) {
    for ((out, value), curve) in output.iter_mut().zip(input).zip(curves) {
        *out = curve[usize::from(value >> 8)];
    }
}

/// `FastIdentity16`
pub(crate) fn fast_identity16(channels: usize, input: &Words, output: &mut Words) {
    for (out, value) in output.iter_mut().zip(input).take(channels) {
        *out = *value;
    }
}

/// A stage as a matrix of three by three and its offset.
fn matrix3(stage: &Stage) -> Option<(Mat3, Option<&[f64]>)> {
    if stage.input_channels != 3 || stage.output_channels != 3 {
        return None;
    }
    match &stage.data {
        StageData::Matrix { double, offset } => {
            Some((Mat3::from_slice(double)?, offset.as_deref()))
        }
        _ => None,
    }
}

/// `OptimizeByJoiningCurves`: if the target LUT holds only curves, the
/// optimization procedure is to join all those curves together. That only
/// works on curves and does not work on matrices.
///
/// Returns the new pipeline, and whether it has no use for a cache, which is
/// always so.
fn optimize_by_joining_curves(src: &Pipeline) -> Option<(Pipeline, bool)> {
    /// `PRELINEARIZATION_POINTS`
    const PRELINEARIZATION_POINTS: usize = 4096;

    // Only curves in this LUT?
    let only_curves = |stage: &Stage| matches!(stage.data, StageData::Curves(_));
    if !src.elements.iter().all(only_curves) {
        return None;
    }

    // Allocate an empty LUT
    let channels = src.input_channels;
    let mut dest = Pipeline::alloc(channels, src.output_channels)?;

    // Compute 16 bit result by using floating point
    let mut tables = vec![Vec::with_capacity(PRELINEARIZATION_POINTS); channels];
    for i in 0..PRELINEARIZATION_POINTS {
        let value = (i as f64 / (PRELINEARIZATION_POINTS - 1) as f64) as f32;
        let out = src.eval_float(&[value; MAX_CHANNELS]);
        for (table, value) in tables.iter_mut().zip(out) {
            table.push(quick_saturate_word(f64::from(value) * 65535.0));
        }
    }
    let curves: Option<Vec<Rc<ToneCurve>>> = tables
        .into_iter()
        .map(|table| ToneCurve::build_tabulated16(table).map(Rc::new))
        .collect();
    let curves = curves?;

    // Maybe the curves are linear at the end, `AllCurvesAreLinear`
    if curves.iter().all(|curve| curve.is_linear()) {
        // LUT optimizes to nothing. Set the identity LUT
        dest.insert_at_begin(Stage::alloc_identity(channels))?;
        dest.eval16_fn = Eval16::Identity;
    } else {
        // The curves are to be applied in 8 bits, we can save memory:
        // `CurvesAlloc`
        let curves8 = curves.iter().map(|curve| {
            let mut table = [0; 256];
            for (i, out) in table.iter_mut().enumerate() {
                *out = curve.eval16(from_8_to_16(i as u8));
            }
            table
        });
        let curves8 = Eval16::Curves8(curves8.collect());
        dest.insert_at_begin(Stage::alloc_tone_curves(curves)?)?;
        dest.eval16_fn = curves8;
    }
    Some((dest, true))
}

/// `OptimizeMatrixShaper`, for an input of 8 bits: shaper-matrix-matrix-shaper
/// or shaper-matrix-shaper, which is very frequent when combining two
/// matrix-shaper profiles.
///
/// Returns the new pipeline, and whether it has no use for a cache.
fn optimize_matrix_shaper(src: &Pipeline) -> Option<(Pipeline, bool)> {
    // Only works on RGB to RGB
    let (curve1, res, offset, curve2) = match src.elements.as_slice() {
        [curve1, matrix1, matrix2, curve2] => {
            // Get both matrices. Input offset should be zero
            let (data1, None) = matrix3(matrix1)? else {
                return None;
            };
            let (data2, offset) = matrix3(matrix2)?;
            // Multiply both matrices to get the result. Only 2nd matrix has
            // offset, or it is zero
            (curve1, data2.per(&data1), offset, curve2)
        }
        [curve1, matrix1, curve2] => {
            let (data, offset) = matrix3(matrix1)?;
            (curve1, data, offset, curve2)
        }
        // Not optimizeable this time
        _ => return None,
    };
    let (StageData::Curves(curves1), StageData::Curves(curves2)) = (&curve1.data, &curve2.data)
    else {
        return None;
    };

    // Now the result is in res + offset. Maybe is a plain identity? Then we
    // can get rid of full matrix
    let identity_mat = res.is_identity() && offset.is_none();

    // Allocate an empty LUT and assemble the new one
    let mut dest = Pipeline::alloc(src.input_channels, src.output_channels)?;
    dest.insert_at_begin(curve1.clone())?;
    if !identity_mat {
        let offset = offset.and_then(|offset| offset.try_into().ok());
        dest.insert_at_end(Stage::alloc_matrix3(&res, offset))?;
    }
    dest.insert_at_end(curve2.clone())?;

    if identity_mat {
        // If identity on matrix, we can further optimize the curves, so call
        // the join curves routine
        return Some(optimize_by_joining_curves(&dest).unwrap_or((dest, false)));
    }

    // In this particular optimization, cache does not help as it takes more
    // time to deal with the cache than with the pixel handling
    let shaper = MatShaper8Data::new(curves1, &res, offset, curves2)?;
    dest.eval16_fn = Eval16::MatShaper(Rc::new(shaper));
    Some((dest, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gamma(value: f64) -> Stage {
        let curve = Rc::new(ToneCurve::build_parametric(1, &[value]).unwrap());
        Stage::alloc_tone_curves(vec![curve; 3]).unwrap()
    }

    fn matrix(diagonal: f64) -> Stage {
        Stage::alloc_matrix3(&Mat3::IDENTITY.scaled(diagonal), None)
    }

    fn pipeline(stages: Vec<Stage>) -> Pipeline {
        let mut lut = Pipeline::alloc(3, 3).unwrap();
        for stage in stages {
            lut.insert_at_end(stage).unwrap();
        }
        lut
    }

    #[test]
    fn pairs_disappear() {
        let mut lut = pipeline(vec![
            Stage::alloc_xyz_to_lab(),
            Stage::alloc_lab_v4_to_v2(),
            Stage::alloc_identity_clut(3),
            Stage::alloc_lab_v2_to_v4(),
            Stage::alloc_lab_to_xyz(),
        ]);
        lut.optimize_lossless();
        assert!(lut.elements.is_empty());
        assert!(matches!(lut.eval16_fn, Eval16::Identity));

        let mut lut = pipeline(vec![matrix(2.0), matrix(3.0), matrix(4.0), gamma(2.0)]);
        lut.optimize_lossless();
        assert_eq!(lut.elements.len(), 2);
        let (product, _) = matrix3(&lut.elements[0]).unwrap();
        assert_eq!(product, Mat3::IDENTITY.scaled(24.0));
        let mut lut = pipeline(vec![matrix(2.0), matrix(0.5)]);
        lut.optimize_lossless();
        assert!(lut.elements.is_empty());
    }

    /// The largest difference between two evaluations of all grays and some
    /// colours.
    fn difference(exact: &Pipeline, optimized: &Pipeline) -> i32 {
        let mut largest = 0;
        for i in 0..=255u8 {
            let mut input = [0; MAX_CHANNELS];
            input[0] = from_8_to_16(i);
            input[1] = from_8_to_16(i.wrapping_mul(7));
            input[2] = from_8_to_16(255 - i);
            let (mut a, mut b) = ([0; MAX_CHANNELS], [0; MAX_CHANNELS]);
            exact.eval16(&input, &mut a);
            optimized.eval16(&input, &mut b);
            for (a, b) in a.iter().zip(b) {
                let diff = i32::from(from_16_to_8(*a)) - i32::from(from_16_to_8(b));
                largest = largest.max(diff.abs());
            }
        }
        largest
    }

    #[test]
    fn optimized_is_close_to_exact() {
        let half = pipeline(vec![gamma(1.8), matrix(0.9), gamma(0.5)]);
        let joined = pipeline(vec![gamma(1.8), gamma(0.5)]);
        let both = pipeline(vec![gamma(1.8), matrix(0.5), matrix(2.0), gamma(0.5)]);
        for (exact, is_shaper) in [(half, true), (joined, false), (both, false)] {
            let mut optimized = exact.clone();
            assert!(optimized.optimize_8bit(3));
            assert_eq!(
                matches!(optimized.eval16_fn, Eval16::MatShaper(_)),
                is_shaper
            );
            assert!(difference(&exact, &optimized) <= 1);
        }

        let mut nothing = pipeline(vec![gamma(2.0), gamma(0.5)]);
        assert!(nothing.optimize_8bit(3));
        assert!(matches!(nothing.eval16_fn, Eval16::Identity));
        let mut plain = pipeline(vec![gamma(2.0), Stage::alloc_xyz_to_lab()]);
        assert!(!plain.optimize_8bit(3));
        assert!(matches!(plain.eval16_fn, Eval16::Default));
    }
}
