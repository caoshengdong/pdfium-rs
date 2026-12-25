// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/render/cpdf_docrenderdata.cpp, cpdf_docrenderdata.h

//! `CPDF_DocRenderData`: what the renderer keeps for a document: transfer
//! functions, and the glyphs of Type 3 fonts while a text is drawn.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use font::Font;
use page::function::Function;
use page::transferfunc::{CHANNEL_SAMPLE_SIZE, TransferFunc};
use parser::{Document, Object, RenderDataIface};

use crate::type3cache::Type3Cache;
use crate::util::{object_addr, round_to_byte};

/// `kMaxOutputs`
const MAX_OUTPUTS: usize = 16;

/// `CPDF_DocRenderData`
///
/// As in PDFium the entries of the maps are weak: they are there for as long
/// as somebody uses them. A transfer function is kept by the graphics states
/// that it was made for.
#[derive(Default)]
pub struct DocRenderData {
    /// By the address of the font. The cache holds its font, so that the
    /// address stays its own while the cache is there.
    type3_face_map: RefCell<HashMap<*const Font, Weak<Type3Cache>>>,
    /// By the address of the object, which is kept.
    transfer_func_map: RefCell<HashMap<usize, (Object, Weak<TransferFunc>)>>,
}

impl RenderDataIface for DocRenderData {
    fn set_document(&self, _doc: Weak<Document>) {}
}

impl std::fmt::Debug for DocRenderData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocRenderData").finish_non_exhaustive()
    }
}

impl DocRenderData {
    /// `CPDF_DocRenderData()`, for [`Document::new`].
    pub fn new() -> Rc<Self> {
        Rc::default()
    }

    /// `CPDF_DocRenderData::FromDocument`: `None` for a document that was
    /// made without.
    pub fn from_document(doc: &Document) -> Option<Rc<DocRenderData>> {
        let render_data: Rc<dyn Any> = doc.get_render_data()?;
        render_data.downcast::<DocRenderData>().ok()
    }

    /// `CPDF_DocRenderData::GetCachedType3`
    pub fn get_cached_type3(&self, font: &Rc<Font>) -> Rc<Type3Cache> {
        let mut map = self.type3_face_map.borrow_mut();
        let key = Rc::as_ptr(font);
        if let Some(cache) = map.get(&key).and_then(Weak::upgrade) {
            return cache;
        }

        let cache = Rc::new(Type3Cache::new(Rc::clone(font)));
        map.insert(key, Rc::downgrade(&cache));
        cache
    }

    /// `CPDF_DocRenderData::GetTransferFunc`: the transfer function of a /TR.
    /// `None` if it is no function.
    pub fn get_transfer_func(&self, obj: &Object) -> Option<Rc<TransferFunc>> {
        let mut map = self.transfer_func_map.borrow_mut();
        let key = object_addr(obj);
        if let Some(func) = map.get(&key).and_then(|(_, func)| func.upgrade()) {
            return Some(func);
        }

        let func = Rc::new(Self::create_transfer_func(obj)?);
        map.insert(key, (obj.clone(), Rc::downgrade(&func)));
        Some(func)
    }

    /// `CPDF_DocRenderData::CreateTransferFunc`: the tables of a function
    /// for all colours, or of an array of three, one for each.
    pub(crate) fn create_transfer_func(obj: &Object) -> Option<TransferFunc> {
        let mut output = [0.0_f32; MAX_OUTPUTS];
        let mut identity = true;
        let mut samples = [[0_u8; CHANNEL_SAMPLE_SIZE]; 3];
        if let Some(array) = obj.as_array() {
            if array.size() < 3 {
                return None;
            }
            let load = |i| Function::load(array.get_direct_object_at(i));
            let funcs = [load(0)?, load(1)?, load(2)?];
            // The outputs of a function that fails are those of the one
            // before it, so that the order matters.
            for v in 0..CHANNEL_SAMPLE_SIZE {
                let input = v as f32 / 255.0;
                for (func, samples) in funcs.iter().zip(&mut samples) {
                    if func.output_count() as usize > MAX_OUTPUTS {
                        samples[v] = v as u8;
                        continue;
                    }
                    let _ = func.call(&[input], &mut output);
                    let o = round_to_byte(output[0]);
                    if usize::from(o) != v {
                        identity = false;
                    }
                    samples[v] = o;
                }
            }
        } else {
            let func = Function::load(Some(obj.clone()))?;
            for v in 0..CHANNEL_SAMPLE_SIZE {
                let input = v as f32 / 255.0;
                if func.output_count() as usize <= MAX_OUTPUTS {
                    let _ = func.call(&[input], &mut output);
                }
                let o = round_to_byte(output[0]);
                if usize::from(o) != v {
                    identity = false;
                }
                for channel in &mut samples {
                    channel[v] = o;
                }
            }
        }

        let [samples_r, samples_g, samples_b] = samples;
        Some(TransferFunc::new(identity, samples_r, samples_g, samples_b))
    }
}

#[cfg(test)]
#[path = "docrenderdata_tests.rs"]
mod tests;
