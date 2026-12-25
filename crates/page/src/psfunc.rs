// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_psfunc.cpp, cpdf_psfunc.h

//! Type 4 functions: a PostScript calculator program.

use std::cell::RefCell;

use parser::{Object, StreamAcc};

use crate::function::{FunctionBase, VisitedSet};
use crate::psengine::PsEngine;

/// `CPDF_PSFunc`
#[derive(Debug)]
pub struct PsFunc {
    /// Pre-initialized scratch space for `v_call`.
    ps: RefCell<PsEngine>,
}

impl PsFunc {
    /// `CPDF_PSFunc::v_Init`. An object that is not a stream has no program
    /// and is refused.
    pub(crate) fn v_init(
        _base: &mut FunctionBase,
        obj: &Object,
        _visited: &mut VisitedSet,
    ) -> Option<PsFunc> {
        let mut acc = StreamAcc::new(obj.as_stream().cloned());
        acc.load_all_data_filtered();
        let mut ps = PsEngine::new();
        ps.parse(acc.get_span()).then(|| PsFunc {
            ps: RefCell::new(ps),
        })
    }

    /// `CPDF_PSFunc::v_Call`
    pub(crate) fn v_call(&self, base: &FunctionBase, inputs: &[f32], results: &mut [f32]) -> bool {
        // Nothing a program does can call the function again.
        let Ok(mut ps) = self.ps.try_borrow_mut() else {
            return false;
        };
        ps.reset();
        for input in inputs.iter().take(base.inputs as usize) {
            ps.push(*input);
        }
        ps.execute();
        if ps.get_stack_size() < base.outputs {
            return false;
        }

        let outputs = base.outputs as usize;
        if results.len() < outputs {
            return false;
        }
        for i in 0..outputs {
            results[outputs - i - 1] = ps.pop();
        }
        true
    }
}
