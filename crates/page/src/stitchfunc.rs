// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_stitchfunc.cpp,
// cpdf_stitchfunc.h

//! Type 3 functions: functions of one input, each for a part of the domain.

use parser::Object;
use parser::utility::read_array_elements_to_vector;

use crate::function::{Function, FunctionBase, VisitedSet};
use crate::util::object_addr;

/// `kRequiredNumInputs`
const REQUIRED_NUM_INPUTS: u32 = 1;

/// `CPDF_StitchFunc`
#[derive(Debug)]
pub struct StitchFunc {
    sub_functions: Vec<Function>,
    bounds: Vec<f32>,
    encode: Vec<f32>,
}

impl StitchFunc {
    /// `CPDF_StitchFunc::v_Init`
    pub(crate) fn v_init(
        base: &mut FunctionBase,
        obj: &Object,
        visited: &mut VisitedSet,
    ) -> Option<StitchFunc> {
        if base.inputs != REQUIRED_NUM_INPUTS {
            return None;
        }

        let dict = obj.get_dict()?;
        let functions_array = dict.get_array_for("Functions")?;
        let bounds_array = dict.get_array_for("Bounds")?;
        let encode_array = dict.get_array_for("Encode")?;

        let n_subs = u32::try_from(functions_array.size()).ok()?;
        if n_subs == 0 {
            return None;
        }

        // Check array sizes. The checks are slightly relaxed to allow the
        // "Bounds" and "Encode" arrays to have more than the required number
        // of elements.
        {
            if bounds_array.size() < n_subs as usize - 1 {
                return None;
            }

            // `FX_SAFE_UINT32`
            let expected_encode_size = n_subs.checked_mul(2)?;
            if encode_array.size() < expected_encode_size as usize {
                return None;
            }
        }

        // Check sub-functions.
        let mut sub_functions = Vec::new();
        {
            let mut n_outputs: Option<u32> = None;
            for i in 0..n_subs as usize {
                let sub = functions_array.get_direct_object_at(i);
                if let Some(sub) = &sub
                    && object_addr(sub) == object_addr(obj)
                {
                    return None;
                }

                let func = Function::load_with_visited(sub, visited)?;

                // Check that the input dimensionality is 1, and that all
                // output dimensionalities are the same.
                if func.input_count() != REQUIRED_NUM_INPUTS {
                    return None;
                }

                let n_func_outputs = func.output_count();
                if n_func_outputs == 0 {
                    return None;
                }

                match n_outputs {
                    Some(n_outputs) => {
                        if n_outputs != n_func_outputs {
                            return None;
                        }
                    }
                    None => n_outputs = Some(n_func_outputs),
                }

                sub_functions.push(func);
            }
            base.outputs = n_outputs?;
        }

        let mut bounds = Vec::with_capacity(n_subs as usize + 1);
        bounds.push(*base.domains.first()?);
        for i in 0..n_subs as usize - 1 {
            bounds.push(bounds_array.get_float_at(i));
        }
        bounds.push(*base.domains.get(1)?);

        let encode = read_array_elements_to_vector(&encode_array, n_subs as usize * 2);
        Some(StitchFunc {
            sub_functions,
            bounds,
            encode,
        })
    }

    /// `CPDF_StitchFunc::v_Call`
    pub(crate) fn v_call(&self, _base: &FunctionBase, inputs: &[f32], results: &mut [f32]) -> bool {
        let Some(&input) = inputs.first() else {
            return false;
        };
        let mut i = 0;
        while i + 1 < self.sub_functions.len() {
            if input < self.bounds[i + 1] {
                break;
            }
            i += 1;
        }
        let input = FunctionBase::interpolate(
            input,
            self.bounds[i],
            self.bounds[i + 1],
            self.encode[i * 2],
            self.encode[i * 2 + 1],
        );
        self.sub_functions[i].call(&[input], results).is_some()
    }

    /// `CPDF_StitchFunc::GetSubFunctions`
    pub fn get_sub_functions(&self) -> &[Function] {
        &self.sub_functions
    }

    /// `CPDF_StitchFunc::GetBound`: the bounds of the parts, the two ends
    /// of the domain included: one more than there are parts. 0 for one
    /// that is not there (PDFium does not check).
    pub fn get_bound(&self, i: usize) -> f32 {
        self.bounds.get(i).copied().unwrap_or(0.0)
    }

    /// `CPDF_StitchFunc::GetEncode`: the `i`th number of /Encode. 0 for one
    /// that is not there (PDFium does not check).
    pub fn get_encode(&self, i: usize) -> f32 {
        self.encode.get(i).copied().unwrap_or(0.0)
    }
}
