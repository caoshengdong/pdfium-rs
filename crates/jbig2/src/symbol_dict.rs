// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_symbol_dict.cpp,
// jbig2_symbol_dict.h

use std::rc::Rc;

use crate::arith_decoder::ArithCtx;
use crate::image::Image;

/// `CJBig2_SymbolDict`: the exported symbols of a symbol dictionary segment,
/// and the arithmetic coder contexts it leaves behind for a later one.
///
/// A symbol is never written to once it is decoded, so where C++ points at
/// or copies a symbol's bitmap, this port shares it (`Rc`). An entry is
/// `None` for a symbol of no width or height, where C++ has a null pointer.
#[derive(Debug, Default)]
pub struct SymbolDict {
    gb_contexts: Vec<ArithCtx>,
    gr_contexts: Vec<ArithCtx>,
    sdexsyms: Vec<Option<Rc<Image>>>,
}

impl SymbolDict {
    pub fn new() -> Self {
        Self::default()
    }

    /// `DeepCopy`
    pub fn deep_copy(&self) -> Box<SymbolDict> {
        Box::new(SymbolDict {
            gb_contexts: self.gb_contexts.clone(),
            gr_contexts: self.gr_contexts.clone(),
            sdexsyms: self.sdexsyms.clone(),
        })
    }

    /// `AddImage`
    pub fn add_image(&mut self, image: Option<Rc<Image>>) {
        self.sdexsyms.push(image);
    }

    /// `NumImages`
    pub fn num_images(&self) -> usize {
        self.sdexsyms.len()
    }

    /// `GetImage`
    pub fn get_image(&self, index: usize) -> Option<&Rc<Image>> {
        self.sdexsyms.get(index).and_then(Option::as_ref)
    }

    /// `GbContexts`
    pub fn gb_contexts(&self) -> &[ArithCtx] {
        &self.gb_contexts
    }

    /// `GrContexts`
    pub fn gr_contexts(&self) -> &[ArithCtx] {
        &self.gr_contexts
    }

    /// `SetGbContexts`
    pub fn set_gb_contexts(&mut self, gb_contexts: Vec<ArithCtx>) {
        self.gb_contexts = gb_contexts;
    }

    /// `SetGrContexts`
    pub fn set_gr_contexts(&mut self, gr_contexts: Vec<ArithCtx>) {
        self.gr_contexts = gr_contexts;
    }
}
