// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_expintfunc.cpp,
// cpdf_expintfunc.h

//! Type 2 functions: `C0 + x^N * (C1 - C0)`.

use parser::Object;

use crate::function::{FunctionBase, VisitedSet};

/// `CPDF_ExpIntFunc`
#[derive(Debug)]
pub struct ExpIntFunc {
    orig_outputs: u32,
    exponent: f32,
    begin_values: Vec<f32>,
    end_values: Vec<f32>,
}

impl ExpIntFunc {
    /// `CPDF_ExpIntFunc::v_Init`. PDFium accepts more than one input: the
    /// function then has the outputs of each input, one after the other.
    pub(crate) fn v_init(
        base: &mut FunctionBase,
        obj: &Object,
        _visited: &mut VisitedSet,
    ) -> Option<ExpIntFunc> {
        let dict = obj.get_dict()?;
        let exponent = dict.get_number_for("N")?.get_number();

        let array0 = dict.get_array_for("C0");
        if let Some(array0) = &array0
            && base.outputs == 0
        {
            base.outputs = u32::try_from(array0.size()).ok()?;
        }
        if base.outputs == 0 {
            base.outputs = 1;
        }

        let array1 = dict.get_array_for("C1");
        let begin_values = (0..base.outputs as usize)
            .map(|i| array0.as_ref().map_or(0.0, |array| array.get_float_at(i)))
            .collect();
        let end_values = (0..base.outputs as usize)
            .map(|i| array1.as_ref().map_or(1.0, |array| array.get_float_at(i)))
            .collect();

        // `FX_SAFE_UINT32`
        let n_outputs = base.outputs.checked_mul(base.inputs)?;

        let orig_outputs = base.outputs;
        base.outputs = n_outputs;
        Some(ExpIntFunc {
            orig_outputs,
            exponent,
            begin_values,
            end_values,
        })
    }

    /// `CPDF_ExpIntFunc::v_Call`
    pub(crate) fn v_call(&self, base: &FunctionBase, inputs: &[f32], results: &mut [f32]) -> bool {
        let orig_outputs = self.orig_outputs as usize;
        for (i, input) in inputs.iter().enumerate().take(base.inputs as usize) {
            for j in 0..orig_outputs {
                let Some(result) = results.get_mut(i * orig_outputs + j) else {
                    return false;
                };
                *result = self.begin_values[j]
                    + input.powf(self.exponent) * (self.end_values[j] - self.begin_values[j]);
            }
        }
        true
    }

    /// `CPDF_ExpIntFunc::GetOrigOutputs`: the number of outputs for one
    /// input.
    pub fn get_orig_outputs(&self) -> u32 {
        self.orig_outputs
    }

    /// `CPDF_ExpIntFunc::GetExponent`
    pub fn get_exponent(&self) -> f32 {
        self.exponent
    }

    /// `CPDF_ExpIntFunc::GetBeginValues`: /C0.
    pub fn get_begin_values(&self) -> &[f32] {
        &self.begin_values
    }

    /// `CPDF_ExpIntFunc::GetEndValues`: /C1.
    pub fn get_end_values(&self) -> &[f32] {
        &self.end_values
    }
}
