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
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmslut.c

//! Pipelines of stages ("multi process elements").

use std::rc::Rc;

use crate::gamma::{ToneCurve, quantize_val};
use crate::intrp::{InterpParams, MAX_CHANNELS};
use crate::mtrx::Mat3;
use crate::opt::Eval16;
use crate::pcs::{CieLab, CieXyz, MAX_ENCODEABLE_XYZ, lab_to_xyz, xyz_to_lab};
use crate::plugin::quick_saturate_word;

/// `cmsStageSignature`, as far as pipelines hold them here: what a stage is or
/// what it implements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StageSignature {
    CurveSet,
    Matrix,
    CLut,
    Xyz2Lab,
    Lab2Xyz,
    LabV2toV4,
    LabV4toV2,
    Identity,
    Lab2FloatPcs,
    FloatPcs2Lab,
    Xyz2FloatPcs,
    FloatPcs2Xyz,
}

/// The table of a CLUT, `_cmsStageCLutData.Tab`.
#[derive(Debug, Clone)]
pub(crate) enum ClutTable {
    U16(Rc<[u16]>),
    Float(Rc<[f32]>),
}

/// The data of each type of stage.
#[derive(Debug, Clone)]
pub(crate) enum StageData {
    /// `_cmsStageToneCurvesData`
    Curves(Vec<Rc<ToneCurve>>),
    /// `_cmsStageMatrixData`, the matrix by rows.
    Matrix {
        double: Vec<f64>,
        offset: Option<Vec<f64>>,
    },
    /// `_cmsStageCLutData`
    Clut {
        table: ClutTable,
        params: InterpParams,
    },
    Xyz2Lab,
    Lab2Xyz,
    Identity,
}

/// `cmsStage`
#[derive(Debug, Clone)]
pub(crate) struct Stage {
    /// What the stage stands for, which can be more than what it consists of.
    pub(crate) implements: StageSignature,
    pub(crate) input_channels: usize,
    pub(crate) output_channels: usize,
    pub(crate) data: StageData,
}

/// `CubeSize`: the number of nodes of a grid, 0 for an impossible one.
pub(crate) fn cube_size(dims: &[u32]) -> u32 {
    let mut rv: u64 = 1;
    for &dim in dims.iter().rev() {
        if dim <= 1 {
            return 0;
        }
        // Check for overflow
        if rv > u64::from(u32::MAX / dim) {
            return 0;
        }
        rv *= u64::from(dim);
    }
    // Again, prevent overflow
    if rv > u64::from(u32::MAX / 15) {
        return 0;
    }
    rv as u32
}

/// The number of values in a table over a grid, `None` for an impossible one.
pub(crate) fn clut_entries(grid_points: &[u32], output_channels: usize) -> Option<usize> {
    let n = cube_size(grid_points).checked_mul(output_channels as u32)?;
    (n != 0).then_some(n as usize)
}

impl Stage {
    fn new(implements: StageSignature, inputs: usize, outputs: usize, data: StageData) -> Stage {
        Stage {
            implements,
            input_channels: inputs,
            output_channels: outputs,
            data,
        }
    }

    /// `cmsStageAllocIdentity`
    pub(crate) fn alloc_identity(channels: usize) -> Stage {
        Stage::new(
            StageSignature::Identity,
            channels,
            channels,
            StageData::Identity,
        )
    }

    /// `cmsStageAllocToneCurves`
    pub(crate) fn alloc_tone_curves(curves: Vec<Rc<ToneCurve>>) -> Option<Stage> {
        let n = curves.len();
        (n != 0).then(|| Stage::new(StageSignature::CurveSet, n, n, StageData::Curves(curves)))
    }

    /// `cmsStageAllocMatrix`: `matrix` has a row for each output.
    pub(crate) fn alloc_matrix(
        rows: usize,
        cols: usize,
        matrix: Vec<f64>,
        offset: Option<Vec<f64>>,
    ) -> Option<Stage> {
        if matrix.is_empty() || matrix.len() != rows.checked_mul(cols)? {
            return None;
        }
        Some(Stage::new(
            StageSignature::Matrix,
            cols,
            rows,
            StageData::Matrix {
                double: matrix,
                offset,
            },
        ))
    }

    /// `cmsStageAllocMatrix` for a matrix of three by three.
    pub(crate) fn alloc_matrix3(matrix: &Mat3, offset: Option<[f64; 3]>) -> Stage {
        let data = StageData::Matrix {
            double: matrix.values().collect(),
            offset: offset.map(|o| o.to_vec()),
        };
        Stage::new(StageSignature::Matrix, 3, 3, data)
    }

    /// `cmsStageAllocCLut16bitGranular` and `cmsStageAllocCLutFloatGranular`,
    /// with the table read already.
    pub(crate) fn alloc_clut(
        grid_points: &[u32],
        output_channels: usize,
        table: ClutTable,
    ) -> Option<Stage> {
        let params = InterpParams::new(grid_points, output_channels)?;
        let entries = match &table {
            ClutTable::U16(table) => table.len(),
            ClutTable::Float(table) => table.len(),
        };
        if clut_entries(grid_points, output_channels) != Some(entries) {
            return None;
        }
        Some(Stage::new(
            StageSignature::CLut,
            grid_points.len(),
            output_channels,
            StageData::Clut { table, params },
        ))
    }

    /// `_cmsStageAllocIdentityCLut`: a CLUT of two nodes that copies its input
    /// to its output.
    pub(crate) fn alloc_identity_clut(channels: usize) -> Stage {
        // `IdentitySampler` on `cmsStageSampleCLut16bit`
        let table: Rc<[u16]> = (0..1usize << channels)
            .flat_map(|index| {
                (0..channels).map(move |channel| {
                    let node = index >> (channels - 1 - channel) & 1;
                    quantize_val(node as f64, 2)
                })
            })
            .collect();
        let grid = vec![2; channels];
        // The table has the size of the grid; without one there is nothing to
        // interpolate, which is an identity as well.
        let stage = Stage::alloc_clut(&grid, channels, ClutTable::U16(table));
        let mut stage = stage.unwrap_or_else(|| Stage::alloc_identity(channels));
        stage.implements = StageSignature::Identity;
        stage
    }

    /// `_cmsStageAllocLab2XYZ`
    pub(crate) fn alloc_lab_to_xyz() -> Stage {
        Stage::new(StageSignature::Lab2Xyz, 3, 3, StageData::Lab2Xyz)
    }

    /// `_cmsStageAllocXYZ2Lab`
    pub(crate) fn alloc_xyz_to_lab() -> Stage {
        Stage::new(StageSignature::Xyz2Lab, 3, 3, StageData::Xyz2Lab)
    }

    fn diagonal(
        implements: StageSignature,
        [x, y, z]: [f64; 3],
        offset: Option<[f64; 3]>,
    ) -> Stage {
        let matrix = Mat3([[x, 0.0, 0.0], [0.0, y, 0.0], [0.0, 0.0, z]]);
        let mut stage = Stage::alloc_matrix3(&matrix, offset);
        stage.implements = implements;
        stage
    }

    /// `_cmsStageAllocLabV2ToV4`
    pub(crate) fn alloc_lab_v2_to_v4() -> Stage {
        Stage::diagonal(StageSignature::LabV2toV4, [65535.0 / 65280.0; 3], None)
    }

    /// `_cmsStageAllocLabV4ToV2`
    pub(crate) fn alloc_lab_v4_to_v2() -> Stage {
        Stage::diagonal(StageSignature::LabV4toV2, [65280.0 / 65535.0; 3], None)
    }

    /// `_cmsStageNormalizeFromLabFloat`
    pub(crate) fn normalize_from_lab_float() -> Stage {
        Stage::diagonal(
            StageSignature::Lab2FloatPcs,
            [1.0 / 100.0, 1.0 / 255.0, 1.0 / 255.0],
            Some([0.0, 128.0 / 255.0, 128.0 / 255.0]),
        )
    }

    /// `_cmsStageNormalizeFromXyzFloat`
    pub(crate) fn normalize_from_xyz_float() -> Stage {
        Stage::diagonal(StageSignature::Xyz2FloatPcs, [32768.0 / 65535.0; 3], None)
    }

    /// `_cmsStageNormalizeToLabFloat`
    pub(crate) fn normalize_to_lab_float() -> Stage {
        Stage::diagonal(
            StageSignature::FloatPcs2Lab,
            [100.0, 255.0, 255.0],
            Some([0.0, -128.0, -128.0]),
        )
    }

    /// `_cmsStageNormalizeToXyzFloat`
    pub(crate) fn normalize_to_xyz_float() -> Stage {
        Stage::diagonal(StageSignature::FloatPcs2Xyz, [65535.0 / 32768.0; 3], None)
    }

    /// `EvalPtr`: evaluates the stage. The slices have [`MAX_CHANNELS`]
    /// values.
    fn eval(&self, input: &Values, output: &mut Values) {
        match &self.data {
            // `EvaluateIdentity`
            StageData::Identity => *output = *input,
            // `EvaluateCurves`
            StageData::Curves(curves) => {
                for ((out, value), curve) in output.iter_mut().zip(input).zip(curves) {
                    *out = curve.eval_float(*value);
                }
            }
            // `EvaluateMatrix`
            StageData::Matrix { double, offset } => {
                let rows = double.chunks_exact(self.input_channels.max(1));
                for (i, (out, row)) in output.iter_mut().zip(rows).enumerate() {
                    let mut tmp = 0.0;
                    for (value, factor) in input.iter().zip(row) {
                        tmp += f64::from(*value) * factor;
                    }
                    if let Some(offset) = offset {
                        tmp += offset.get(i).copied().unwrap_or(0.0);
                    }
                    *out = tmp as f32;
                }
            }
            StageData::Clut { table, params } => match table {
                // `EvaluateCLUTfloat`
                ClutTable::Float(table) => params.lerp_float(table, input, output),
                // `EvaluateCLUTfloatIn16`
                ClutTable::U16(table) => {
                    let mut in16 = [0; MAX_CHANNELS];
                    let mut out16 = [0; MAX_CHANNELS];
                    from_float_to_16(input, &mut in16, self.input_channels);
                    params.lerp16(table, &in16, &mut out16);
                    from_16_to_float(&out16, output, self.output_channels);
                }
            },
            // `EvaluateLab2XYZ`
            StageData::Lab2Xyz => {
                // V4 rules
                let xyz = lab_to_xyz(&CieLab {
                    l: f64::from(input[0]) * 100.0,
                    a: f64::from(input[1]) * 255.0 - 128.0,
                    b: f64::from(input[2]) * 255.0 - 128.0,
                });
                // From XYZ, range 0..19997 to 0..1.0, note that 1.99997 comes
                // from 0xffff encoded as 1.15 fixed point, so
                // 1 + (32767.0 / 32768.0)
                output[0] = (xyz.x / MAX_ENCODEABLE_XYZ) as f32;
                output[1] = (xyz.y / MAX_ENCODEABLE_XYZ) as f32;
                output[2] = (xyz.z / MAX_ENCODEABLE_XYZ) as f32;
            }
            // `EvaluateXYZ2Lab`
            StageData::Xyz2Lab => {
                // From 0..1.0 to XYZ
                let lab = xyz_to_lab(&CieXyz {
                    x: f64::from(input[0]) * MAX_ENCODEABLE_XYZ,
                    y: f64::from(input[1]) * MAX_ENCODEABLE_XYZ,
                    z: f64::from(input[2]) * MAX_ENCODEABLE_XYZ,
                });
                // From V4 Lab to 0..1.0
                output[0] = (lab.l / 100.0) as f32;
                output[1] = ((lab.a + 128.0) / 255.0) as f32;
                output[2] = ((lab.b + 128.0) / 255.0) as f32;
            }
        }
    }
}

/// The values between two stages.
type Values = [f32; MAX_CHANNELS];

/// `FromFloatTo16`
fn from_float_to_16(input: &[f32], output: &mut [u16], n: usize) {
    for (out, value) in output.iter_mut().zip(input).take(n) {
        *out = quick_saturate_word(f64::from(*value) * 65535.0);
    }
}

/// `From16ToFloat`
fn from_16_to_float(input: &[u16], output: &mut [f32], n: usize) {
    for (out, value) in output.iter_mut().zip(input).take(n) {
        *out = f32::from(*value) / 65535.0;
    }
}

/// `cmsPipeline`
#[derive(Debug, Clone)]
pub(crate) struct Pipeline {
    pub(crate) elements: Vec<Stage>,
    pub(crate) input_channels: usize,
    pub(crate) output_channels: usize,
    /// `Eval16Fn` and the private data of an optimization.
    pub(crate) eval16_fn: Eval16,
}

impl Pipeline {
    /// `cmsPipelineAlloc`. A value of zero in channels is allowed as
    /// placeholder.
    pub(crate) fn alloc(input_channels: usize, output_channels: usize) -> Option<Pipeline> {
        if input_channels >= MAX_CHANNELS || output_channels >= MAX_CHANNELS {
            return None;
        }
        Some(Pipeline {
            elements: Vec::new(),
            input_channels,
            output_channels,
            eval16_fn: Eval16::Default,
        })
    }

    /// `BlessLUT`, after a stage has been put in at `position`: sets up the
    /// channel count and checks that the chain is consistent there. The rest
    /// of it is, since a pipeline that fails here is never used again.
    fn bless(&mut self, position: usize) -> Option<()> {
        self.input_channels = self.elements.first()?.input_channels;
        self.output_channels = self.elements.last()?.output_channels;
        let around = self.elements.get(position.saturating_sub(1)..)?;
        let mut pairs = around.windows(2).take(2);
        pairs
            .all(|pair| pair[1].input_channels == pair[0].output_channels)
            .then_some(())
    }

    /// `cmsPipelineInsertStage` with `cmsAT_BEGIN`; `None` if the number of
    /// channels does not match.
    pub(crate) fn insert_at_begin(&mut self, stage: Stage) -> Option<()> {
        self.elements.insert(0, stage);
        self.bless(0)
    }

    /// `cmsPipelineInsertStage` with `cmsAT_END`; `None` if the number of
    /// channels does not match.
    pub(crate) fn insert_at_end(&mut self, stage: Stage) -> Option<()> {
        self.elements.push(stage);
        self.bless(self.elements.len() - 1)
    }

    /// `cmsPipelineCat`: appends the stages of `other`.
    pub(crate) fn cat(&mut self, other: &Pipeline) -> Option<()> {
        // If both LUTS does not have elements, we need to inherit the number
        // of channels
        if self.elements.is_empty() && other.elements.is_empty() {
            self.input_channels = other.input_channels;
            self.output_channels = other.output_channels;
        }
        for stage in &other.elements {
            self.insert_at_end(stage.clone())?;
        }
        Some(())
    }

    fn eval_stages(&self, mut values: Values) -> Values {
        // Two buffers that take turns. What a stage does not write stays from
        // the stage before the last, as in the original.
        let mut other = [0.0; MAX_CHANNELS];
        for stage in &self.elements {
            stage.eval(&values, &mut other);
            std::mem::swap(&mut values, &mut other);
        }
        values
    }

    /// `_LUTeval16`: evaluates every stage, in floating point.
    pub(crate) fn lut_eval16(&self, input: &[u16; MAX_CHANNELS], output: &mut [u16; MAX_CHANNELS]) {
        let mut storage = [0.0; MAX_CHANNELS];
        from_16_to_float(input, &mut storage, self.input_channels);
        let storage = self.eval_stages(storage);
        from_float_to_16(&storage, output, self.output_channels);
    }

    /// `cmsPipelineEvalFloat`, `_LUTevalFloat`
    pub(crate) fn eval_float(&self, input: &Values) -> Values {
        let mut storage = [0.0; MAX_CHANNELS];
        let n = self.input_channels.min(MAX_CHANNELS);
        storage[..n].copy_from_slice(&input[..n]);
        self.eval_stages(storage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cube() {
        assert_eq!(cube_size(&[2, 3, 4]), 24);
        assert_eq!(cube_size(&[2, 1]), 0);
        assert_eq!(cube_size(&[255; 4]), 0);
        assert_eq!(cube_size(&[255; 3]), 255 * 255 * 255);
        assert_eq!(cube_size(&[255; 15]), 0);
        assert_eq!(clut_entries(&[2], 0), None);
    }

    #[test]
    fn channels_must_match() {
        let mut lut = Pipeline::alloc(3, 3).unwrap();
        assert!(Pipeline::alloc(16, 3).is_none());
        lut.insert_at_end(Stage::alloc_matrix(1, 3, vec![1.0; 3], None).unwrap())
            .unwrap();
        assert_eq!((lut.input_channels, lut.output_channels), (3, 1));
        lut.insert_at_begin(Stage::alloc_xyz_to_lab()).unwrap();
        assert!(
            lut.clone()
                .insert_at_end(Stage::alloc_identity(3))
                .is_none()
        );
        assert!(
            lut.clone()
                .insert_at_begin(Stage::alloc_identity(4))
                .is_none()
        );
        assert!(Stage::alloc_matrix(0, 3, Vec::new(), None).is_none());
    }

    #[test]
    fn identity_clut() {
        let mut lut = Pipeline::alloc(3, 3).unwrap();
        lut.insert_at_begin(Stage::alloc_identity_clut(3)).unwrap();
        let mut input = [0; MAX_CHANNELS];
        input[..3].copy_from_slice(&[0, 0x8080, 0xffff]);
        let mut output = [0; MAX_CHANNELS];
        lut.lut_eval16(&input, &mut output);
        assert_eq!(output, input);
    }
}
