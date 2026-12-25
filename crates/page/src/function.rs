// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_function.cpp, cpdf_function.h

//! PDF functions: what is common to the four types.
//!
//! PDFium has a base class and a subclass for each type. Here a
//! [`Function`] has the members of the base class ([`FunctionBase`]) and one
//! of the four types of [`sampledfunc`](crate::sampledfunc),
//! [`expintfunc`](crate::expintfunc), [`stitchfunc`](crate::stitchfunc) and
//! [`psfunc`](crate::psfunc).

use parser::Object;
use parser::utility::read_array_elements_to_vector;

use crate::expintfunc::ExpIntFunc;
use crate::psfunc::PsFunc;
use crate::sampledfunc::SampledFunc;
use crate::stitchfunc::StitchFunc;
use crate::util::{AddrSet, clamp, object_addr};

/// `CPDF_Function::VisitedSet`: the function objects that are being loaded.
pub(crate) type VisitedSet = AddrSet;

/// `CPDF_Function::Type`. Valid values are from ISO 32000-1:2008 spec,
/// table 38. DO NOT CHANGE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionType {
    /// `kTypeInvalid`
    Invalid = -1,
    /// `kType0Sampled`
    Type0Sampled = 0,
    /// `kType2ExponentialInterpolation`
    Type2ExponentialInterpolation = 2,
    /// `kType3Stitching`
    Type3Stitching = 3,
    /// `kType4PostScript`
    Type4PostScript = 4,
}

/// `IntegerToFunctionType`
fn integer_to_function_type(i_type: i32) -> FunctionType {
    match i_type {
        0 => FunctionType::Type0Sampled,
        2 => FunctionType::Type2ExponentialInterpolation,
        3 => FunctionType::Type3Stitching,
        4 => FunctionType::Type4PostScript,
        _ => FunctionType::Invalid,
    }
}

/// The members of `CPDF_Function` that its subclasses read and, for the
/// number of outputs, set while they are initialized.
#[derive(Debug)]
pub struct FunctionBase {
    pub(crate) type_: FunctionType,
    pub(crate) inputs: u32,
    pub(crate) outputs: u32,
    pub(crate) domains: Vec<f32>,
    pub(crate) ranges: Vec<f32>,
}

impl FunctionBase {
    /// `CPDF_Function::Interpolate`. See PDF Reference 1.7, page 170.
    pub fn interpolate(x: f32, xmin: f32, xmax: f32, ymin: f32, ymax: f32) -> f32 {
        let divisor = xmax - xmin;
        ymin + if divisor != 0.0 {
            (x - xmin) * (ymax - ymin) / divisor
        } else {
            0.0
        }
    }
}

/// The subclass of a `CPDF_Function`.
#[derive(Debug)]
enum FunctionKind {
    Sampled(SampledFunc),
    ExpInt(ExpIntFunc),
    Stitch(StitchFunc),
    Ps(Box<PsFunc>),
}

/// `CPDF_Function`: a function of m inputs and n outputs.
#[derive(Debug)]
pub struct Function {
    base: FunctionBase,
    kind: FunctionKind,
}

impl Function {
    /// `CPDF_Function::Load(RetainPtr<const CPDF_Object> pFuncObj)`: the
    /// function of a dictionary or a stream. `None` for anything that is not
    /// a valid function, a function that contains itself included.
    pub fn load(func_obj: Option<Object>) -> Option<Function> {
        let mut visited = VisitedSet::new();
        Self::load_with_visited(func_obj, &mut visited)
    }

    /// `CPDF_Function::Load(RetainPtr<const CPDF_Object> pFuncObj,
    /// VisitedSet* pVisited)`
    pub(crate) fn load_with_visited(
        func_obj: Option<Object>,
        visited: &mut VisitedSet,
    ) -> Option<Function> {
        let func_obj = func_obj?;

        let addr = object_addr(&func_obj);
        if visited.contains(&addr) {
            return None;
        }

        // `ScopedSetInsertion`
        visited.insert(addr);
        let function = Self::load_visited(&func_obj, visited);
        visited.remove(&addr);
        function
    }

    fn load_visited(func_obj: &Object, visited: &mut VisitedSet) -> Option<Function> {
        let i_type = match func_obj {
            Object::Stream(stream) => stream.get_dict().get_integer_for("FunctionType"),
            Object::Dictionary(dict) => dict.get_integer_for("FunctionType"),
            _ => -1,
        };

        let type_ = integer_to_function_type(i_type);
        if type_ == FunctionType::Invalid {
            return None;
        }
        Self::init(type_, func_obj, visited)
    }

    /// `CPDF_Function::Init`. `obj` is a dictionary or a stream.
    fn init(type_: FunctionType, obj: &Object, visited: &mut VisitedSet) -> Option<Function> {
        let dict = match obj {
            Object::Stream(stream) => stream.get_dict(),
            Object::Dictionary(dict) => dict.clone(),
            _ => return None,
        };

        let domains = dict.get_array_for("Domain")?;

        let inputs = u32::try_from(domains.size()).ok()? / 2;
        if inputs == 0 {
            return None;
        }

        let n_inputs = inputs as usize * 2;
        let domains = read_array_elements_to_vector(&domains, n_inputs);

        let ranges_array = dict.get_array_for("Range");
        let outputs = match &ranges_array {
            Some(ranges) => u32::try_from(ranges.size()).ok()? / 2,
            None => 0,
        };

        // Ranges are required for type 0 and type 4 functions. A non-zero
        // |outputs_| here implied Ranges meets the requirements.
        let range_required =
            type_ == FunctionType::Type0Sampled || type_ == FunctionType::Type4PostScript;
        if range_required && outputs == 0 {
            return None;
        }

        let mut ranges = Vec::new();
        if let (true, Some(ranges_array)) = (outputs > 0, &ranges_array) {
            let n_outputs = outputs as usize * 2;
            ranges = read_array_elements_to_vector(ranges_array, n_outputs);
        }

        let mut base = FunctionBase {
            type_,
            inputs,
            outputs,
            domains,
            ranges,
        };

        let old_outputs = base.outputs;
        let kind = match type_ {
            FunctionType::Type0Sampled => {
                FunctionKind::Sampled(SampledFunc::v_init(&mut base, obj, visited)?)
            }
            FunctionType::Type2ExponentialInterpolation => {
                FunctionKind::ExpInt(ExpIntFunc::v_init(&mut base, obj, visited)?)
            }
            FunctionType::Type3Stitching => {
                FunctionKind::Stitch(StitchFunc::v_init(&mut base, obj, visited)?)
            }
            FunctionType::Type4PostScript => {
                FunctionKind::Ps(Box::new(PsFunc::v_init(&mut base, obj, visited)?))
            }
            FunctionType::Invalid => return None,
        };

        if !base.ranges.is_empty() && base.outputs > old_outputs {
            // PDFium dies when this cannot be allocated; here the function
            // is refused.
            let n_outputs = (base.outputs as usize).checked_mul(2)?;
            base.ranges
                .try_reserve_exact(n_outputs.saturating_sub(base.ranges.len()))
                .ok()?;
            base.ranges.resize(n_outputs, 0.0);
        }
        Some(Function { base, kind })
    }

    /// `CPDF_Function::Call`: the function of `inputs`, which are as many
    /// as the function has inputs, in `results`. The inputs are clamped to
    /// the domain and the results to the range. Returns the number of
    /// results, or `None` when the function cannot be computed.
    ///
    /// PDFium `CHECK`s that `results` has room for
    /// [`output_count`](Self::output_count) values; here that is `None`.
    pub fn call(&self, inputs: &[f32], results: &mut [f32]) -> Option<u32> {
        let base = &self.base;
        if base.inputs as usize != inputs.len() {
            return None;
        }

        let mut clamped_inputs = Vec::with_capacity(inputs.len());
        for (i, input) in inputs.iter().enumerate() {
            let domain1 = *base.domains.get(i * 2)?;
            let domain2 = *base.domains.get(i * 2 + 1)?;
            if domain1 > domain2 {
                return None;
            }

            clamped_inputs.push(clamp(*input, domain1, domain2));
        }
        if results.len() < base.outputs as usize {
            return None;
        }
        if !self.v_call(&clamped_inputs, results) {
            return None;
        }

        if base.ranges.is_empty() {
            return Some(base.outputs);
        }

        for (i, result) in results.iter_mut().enumerate().take(base.outputs as usize) {
            let range1 = *base.ranges.get(i * 2)?;
            let range2 = *base.ranges.get(i * 2 + 1)?;
            if range1 > range2 {
                return None;
            }

            *result = clamp(*result, range1, range2);
        }
        Some(base.outputs)
    }

    /// `v_Call`: `inputs` are in the domain and `results` has room for the
    /// outputs.
    fn v_call(&self, inputs: &[f32], results: &mut [f32]) -> bool {
        match &self.kind {
            FunctionKind::Sampled(func) => func.v_call(&self.base, inputs, results),
            FunctionKind::ExpInt(func) => func.v_call(&self.base, inputs, results),
            FunctionKind::Stitch(func) => func.v_call(&self.base, inputs, results),
            FunctionKind::Ps(func) => func.v_call(&self.base, inputs, results),
        }
    }

    /// The type of the function.
    pub fn function_type(&self) -> FunctionType {
        self.base.type_
    }

    /// `CPDF_Function::InputCount`
    pub fn input_count(&self) -> u32 {
        self.base.inputs
    }

    /// `CPDF_Function::OutputCount`
    pub fn output_count(&self) -> u32 {
        self.base.outputs
    }

    /// `CPDF_Function::GetDomain`: the `i`th number of /Domain. 0 for one
    /// that is not there (PDFium does not check).
    pub fn get_domain(&self, i: usize) -> f32 {
        self.base.domains.get(i).copied().unwrap_or(0.0)
    }

    /// `CPDF_Function::GetRange`: the `i`th number of /Range. 0 for one
    /// that is not there (PDFium does not check).
    pub fn get_range(&self, i: usize) -> f32 {
        self.base.ranges.get(i).copied().unwrap_or(0.0)
    }

    /// `CPDF_Function::Interpolate`
    pub fn interpolate(&self, x: f32, xmin: f32, xmax: f32, ymin: f32, ymax: f32) -> f32 {
        FunctionBase::interpolate(x, xmin, xmax, ymin, ymax)
    }

    /// `CPDF_Function::ToSampledFunc`
    pub fn to_sampled_func(&self) -> Option<&SampledFunc> {
        match &self.kind {
            FunctionKind::Sampled(func) => Some(func),
            _ => None,
        }
    }

    /// `CPDF_Function::ToExpIntFunc`
    pub fn to_exp_int_func(&self) -> Option<&ExpIntFunc> {
        match &self.kind {
            FunctionKind::ExpInt(func) => Some(func),
            _ => None,
        }
    }

    /// `CPDF_Function::ToStitchFunc`
    pub fn to_stitch_func(&self) -> Option<&StitchFunc> {
        match &self.kind {
            FunctionKind::Stitch(func) => Some(func),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/page/cpdf_function_unittest.cpp
    // (Copyright 2020 The PDFium Authors), and tests of the four types.

    use parser::{Array, Dictionary, Number};

    use super::*;
    use crate::test_support::{assert_float_eq, dict, int, nums, stream};

    #[test]
    fn bad_function_type() {
        let dict = Dictionary::new();
        dict.set_for("FunctionType", Number::new_int(-2));
        assert!(Function::load(Some(dict.clone().into())).is_none());

        dict.set_for("FunctionType", Number::new_int(5));
        assert!(Function::load(Some(dict.into())).is_none());
    }

    #[test]
    fn no_domain() {
        let dict = Dictionary::new();
        dict.set_for("FunctionType", Number::new_int(0));
        assert!(Function::load(Some(dict.into())).is_none());
    }

    #[test]
    fn empty_domain() {
        let dict = Dictionary::new();
        dict.set_for("FunctionType", Number::new_int(0));
        dict.set_for("Domain", Array::new());
        assert!(Function::load(Some(dict.into())).is_none());
    }

    #[test]
    fn no_range() {
        let dict = Dictionary::new();
        dict.set_for("FunctionType", Number::new_int(0));

        let array = Array::new();
        array.append(Number::new_int(0));
        array.append(Number::new_int(10));
        dict.set_for("Domain", array);
        assert!(Function::load(Some(dict.into())).is_none());
    }

    // The tests below are not PDFium's.

    #[test]
    fn not_a_function() {
        assert!(Function::load(None).is_none());
        assert!(Function::load(Some(int(2))).is_none());
        assert!(Function::load(Some(nums(&[0.0, 1.0]))).is_none());
        // A type 1 function does not exist.
        let function = dict(vec![
            ("FunctionType", int(1)),
            ("Domain", nums(&[0.0, 1.0])),
            ("Range", nums(&[0.0, 1.0])),
        ]);
        assert!(Function::load(Some(function.into())).is_none());
    }

    #[test]
    fn interpolate() {
        assert_eq!(FunctionBase::interpolate(0.5, 0.0, 1.0, 10.0, 20.0), 15.0);
        assert_eq!(FunctionBase::interpolate(3.0, 2.0, 4.0, -1.0, 1.0), 0.0);
        // An empty interval gives the lower bound.
        assert_eq!(FunctionBase::interpolate(3.0, 2.0, 2.0, 5.0, 9.0), 5.0);
    }

    #[test]
    fn call_checks_and_clamps() {
        // 0.25 + x * 0.5, with a range.
        let function = Function::load(Some(
            dict(vec![
                ("FunctionType", int(2)),
                ("Domain", nums(&[0.0, 1.0])),
                ("Range", nums(&[0.25, 0.5])),
                ("C0", nums(&[0.25])),
                ("C1", nums(&[0.75])),
                ("N", int(1)),
            ])
            .into(),
        ))
        .unwrap();
        assert_eq!(
            function.function_type(),
            FunctionType::Type2ExponentialInterpolation
        );
        assert_eq!(function.input_count(), 1);
        assert_eq!(function.output_count(), 1);
        assert_eq!(function.get_domain(1), 1.0);
        assert_eq!(function.get_range(0), 0.25);
        assert_eq!(function.get_range(7), 0.0);

        let mut results = [0.0; 1];
        assert_eq!(function.call(&[0.25], &mut results), Some(1));
        assert_float_eq(0.375, results[0]);
        // The input is clamped to the domain, the result to the range.
        assert_eq!(function.call(&[-3.0], &mut results), Some(1));
        assert_eq!(results[0], 0.25);
        assert_eq!(function.call(&[1.0], &mut results), Some(1));
        assert_eq!(results[0], 0.5);
        // The number of inputs has to be right, and there has to be room
        // for the results.
        assert_eq!(function.call(&[], &mut results), None);
        assert_eq!(function.call(&[0.5, 0.5], &mut results), None);
        assert_eq!(function.call(&[0.5], &mut []), None);
    }

    #[test]
    fn reversed_domain_or_range() {
        let load = |domain: &[f32], range: &[f32]| {
            Function::load(Some(
                dict(vec![
                    ("FunctionType", int(2)),
                    ("Domain", nums(domain)),
                    ("Range", nums(range)),
                    ("N", int(1)),
                ])
                .into(),
            ))
            .unwrap()
        };
        let mut results = [0.0; 1];
        assert_eq!(
            load(&[1.0, 0.0], &[0.0, 1.0]).call(&[0.5], &mut results),
            None
        );
        assert_eq!(
            load(&[0.0, 1.0], &[1.0, 0.0]).call(&[0.5], &mut results),
            None
        );
        assert_eq!(
            load(&[0.0, 1.0], &[0.0, 1.0]).call(&[0.5], &mut results),
            Some(1)
        );
    }

    #[test]
    fn function_that_contains_itself() {
        // A stitching function whose only part is itself.
        let function = dict(vec![
            ("FunctionType", int(3)),
            ("Domain", nums(&[0.0, 1.0])),
            ("Bounds", nums(&[])),
            ("Encode", nums(&[0.0, 1.0])),
        ]);
        let functions = Array::new();
        functions.append(function.clone());
        function.set_for("Functions", functions);
        assert!(Function::load(Some(function.into())).is_none());

        // The same one level down.
        let inner = dict(vec![
            ("FunctionType", int(3)),
            ("Domain", nums(&[0.0, 1.0])),
            ("Bounds", nums(&[])),
            ("Encode", nums(&[0.0, 1.0])),
        ]);
        let outer = dict(vec![
            ("FunctionType", int(3)),
            ("Domain", nums(&[0.0, 1.0])),
            ("Bounds", nums(&[])),
            ("Encode", nums(&[0.0, 1.0])),
        ]);
        let inner_functions = Array::new();
        inner_functions.append(outer.clone());
        inner.set_for("Functions", inner_functions);
        let outer_functions = Array::new();
        outer_functions.append(inner);
        outer.set_for("Functions", outer_functions);
        assert!(Function::load(Some(outer.into())).is_none());
    }

    #[test]
    fn ranges_grow_with_the_outputs() {
        // An exponential function of two inputs and a range of one output
        // has two outputs; the range that is added is [0, 0].
        let function = Function::load(Some(
            dict(vec![
                ("FunctionType", int(2)),
                ("Domain", nums(&[0.0, 1.0, 0.0, 1.0])),
                ("Range", nums(&[0.0, 1.0])),
                ("N", int(1)),
            ])
            .into(),
        ))
        .unwrap();
        assert_eq!(function.input_count(), 2);
        assert_eq!(function.output_count(), 2);
        let mut results = [9.0; 2];
        assert_eq!(function.call(&[0.25, 0.75], &mut results), Some(2));
        assert_eq!(results, [0.25, 0.0]);
    }

    #[test]
    fn postscript_function() {
        let function = Function::load(Some(
            stream(
                b"{ 2 copy add 3 1 roll mul }",
                vec![
                    ("FunctionType", int(4)),
                    ("Domain", nums(&[0.0, 10.0, 0.0, 10.0])),
                    ("Range", nums(&[0.0, 100.0, 0.0, 20.0])),
                ],
            )
            .into(),
        ))
        .unwrap();
        assert_eq!(function.function_type(), FunctionType::Type4PostScript);
        assert_eq!(function.input_count(), 2);
        assert_eq!(function.output_count(), 2);
        let mut results = [0.0; 2];
        assert_eq!(function.call(&[3.0, 4.0], &mut results), Some(2));
        assert_eq!(results, [7.0, 12.0]);
        // The second result is clamped to its range.
        assert_eq!(function.call(&[9.0, 9.0], &mut results), Some(2));
        assert_eq!(results, [18.0, 20.0]);
        // The engine starts again for each call.
        assert_eq!(function.call(&[1.0, 2.0], &mut results), Some(2));
        assert_eq!(results, [3.0, 2.0]);
    }

    #[test]
    fn postscript_function_needs_a_program_and_enough_results() {
        let load = |program: &[u8]| {
            Function::load(Some(
                stream(
                    program,
                    vec![
                        ("FunctionType", int(4)),
                        ("Domain", nums(&[0.0, 1.0])),
                        ("Range", nums(&[0.0, 1.0, 0.0, 1.0])),
                    ],
                )
                .into(),
            ))
        };
        assert!(load(b"").is_none());
        assert!(load(b"dup").is_none());
        assert!(load(b"{ dup").is_none());
        let mut results = [0.0; 2];
        assert_eq!(
            load(b"{ dup }").unwrap().call(&[0.5], &mut results),
            Some(2)
        );
        assert_eq!(results, [0.5, 0.5]);
        // One value is left where two are needed.
        assert_eq!(load(b"{ }").unwrap().call(&[0.5], &mut results), None);
        // A PostScript function that is a dictionary has no program.
        let function = dict(vec![
            ("FunctionType", int(4)),
            ("Domain", nums(&[0.0, 1.0])),
            ("Range", nums(&[0.0, 1.0])),
        ]);
        assert!(Function::load(Some(function.into())).is_none());
    }
}
