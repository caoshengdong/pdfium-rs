// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_generalstate.cpp, cpdf_generalstate.h

//! `CPDF_GeneralState`: what a graphics state dictionary (/ExtGState) sets
//! besides the line style and the font: blending, alpha, the soft mask, the
//! transfer function, overprinting.

use std::cell::RefCell;
use std::rc::Rc;

use fxcrt::{ByteString, Matrix};
use fxge::dib::BlendMode;
use parser::{Dictionary, Object};

use crate::transferfunc::TransferFunc;
use crate::util::id_bytes;

/// `RI_StringToId`
fn ri_string_to_id(ri: &ByteString) -> i32 {
    match id_bytes(ri) {
        b"Abso" => 1,
        b"Satu" => 2,
        b"Perc" => 3,
        _ => 0,
    }
}

/// `GetBlendTypeInternal`: the blend mode by the first four bytes of its
/// name. A name that is not known is Normal.
fn get_blend_type_internal(mode: &ByteString) -> BlendMode {
    match id_bytes(mode) {
        b"Norm" | b"Comp" => BlendMode::Normal,
        b"Mult" => BlendMode::Multiply,
        b"Scre" => BlendMode::Screen,
        b"Over" => BlendMode::Overlay,
        b"Dark" => BlendMode::Darken,
        b"Ligh" => BlendMode::Lighten,
        b"Colo" => match mode.get_length() {
            10 => BlendMode::ColorDodge,
            9 => BlendMode::ColorBurn,
            _ => BlendMode::Color,
        },
        b"Hard" => BlendMode::HardLight,
        b"Soft" => BlendMode::SoftLight,
        b"Diff" => BlendMode::Difference,
        b"Excl" => BlendMode::Exclusion,
        b"Hue" => BlendMode::Hue,
        b"Satu" => BlendMode::Saturation,
        b"Lumi" => BlendMode::Luminosity,
        _ => BlendMode::Normal,
    }
}

/// `CPDF_GeneralState::StateData`
#[derive(Debug)]
struct StateData {
    blend_type: BlendMode,
    soft_mask: Option<Rc<Dictionary>>,
    smask_matrix: Matrix,
    stroke_alpha: f32,
    fill_alpha: f32,
    tr: Option<Object>,
    /// Set by the renderer on objects it only has shared.
    transfer_func: RefCell<Option<Rc<TransferFunc>>>,
    render_intent: i32,
    stroke_adjust: bool,
    alpha_source: bool,
    text_knockout: bool,
    stroke_op: bool,
    fill_op: bool,
    opmode: i32,
    bg: Option<Object>,
    ucr: Option<Object>,
    ht: Option<Object>,
    flatness: f32,
    smoothness: f32,
    /// The resource names of the graphics states that apply to this object.
    graphics_resource_names: Vec<ByteString>,
}

impl Default for StateData {
    fn default() -> Self {
        StateData {
            blend_type: BlendMode::Normal,
            soft_mask: None,
            smask_matrix: Matrix::IDENTITY,
            stroke_alpha: 1.0,
            fill_alpha: 1.0,
            tr: None,
            transfer_func: RefCell::new(None),
            render_intent: 0,
            stroke_adjust: false,
            alpha_source: false,
            text_knockout: false,
            stroke_op: false,
            fill_op: false,
            opmode: 0,
            bg: None,
            ucr: None,
            ht: None,
            flatness: 1.0,
            smoothness: 0.0,
            graphics_resource_names: Vec::new(),
        }
    }
}

impl Clone for StateData {
    /// `StateData(const StateData& that)`. As in PDFium the names of the
    /// graphics states are not copied.
    fn clone(&self) -> Self {
        StateData {
            blend_type: self.blend_type,
            soft_mask: self.soft_mask.clone(),
            smask_matrix: self.smask_matrix,
            stroke_alpha: self.stroke_alpha,
            fill_alpha: self.fill_alpha,
            tr: self.tr.clone(),
            transfer_func: self.transfer_func.clone(),
            render_intent: self.render_intent,
            stroke_adjust: self.stroke_adjust,
            alpha_source: self.alpha_source,
            text_knockout: self.text_knockout,
            stroke_op: self.stroke_op,
            fill_op: self.fill_op,
            opmode: self.opmode,
            bg: self.bg.clone(),
            ucr: self.ucr.clone(),
            ht: self.ht.clone(),
            flatness: self.flatness,
            smoothness: self.smoothness,
            graphics_resource_names: Vec::new(),
        }
    }
}

/// `CPDF_GeneralState`: a `SharedCopyOnWrite<StateData>`.
#[derive(Debug, Clone, Default)]
pub struct GeneralState {
    ref_: Option<Rc<StateData>>,
}

impl GeneralState {
    /// `CPDF_GeneralState()`: a state that has no data yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// `CPDF_GeneralState::Emplace`
    pub fn emplace(&mut self) {
        self.ref_ = Some(Rc::default());
    }

    /// `CPDF_GeneralState::HasRef`
    pub fn has_ref(&self) -> bool {
        self.ref_.is_some()
    }

    fn get_private_copy(&mut self) -> &mut StateData {
        Rc::make_mut(self.ref_.get_or_insert_with(Default::default))
    }

    /// `CPDF_GeneralState::SetRenderIntent`
    pub fn set_render_intent(&mut self, ri: &ByteString) {
        self.get_private_copy().render_intent = ri_string_to_id(ri);
    }

    /// `render_intent_`: 0 for RelativeColorimetric and what is not known,
    /// 1 for AbsoluteColorimetric, 2 for Saturation, 3 for Perceptual.
    /// (PDFium has no getter.)
    pub fn get_render_intent(&self) -> i32 {
        self.ref_.as_ref().map_or(0, |data| data.render_intent)
    }

    /// `CPDF_GeneralState::GetBlendMode`: the name of the blend mode.
    pub fn get_blend_mode(&self) -> &'static str {
        match self.get_blend_type() {
            BlendMode::Normal => "Normal",
            BlendMode::Multiply => "Multiply",
            BlendMode::Screen => "Screen",
            BlendMode::Overlay => "Overlay",
            BlendMode::Darken => "Darken",
            BlendMode::Lighten => "Lighten",
            BlendMode::ColorDodge => "ColorDodge",
            BlendMode::ColorBurn => "ColorBurn",
            BlendMode::HardLight => "HardLight",
            BlendMode::SoftLight => "SoftLight",
            BlendMode::Difference => "Difference",
            BlendMode::Exclusion => "Exclusion",
            BlendMode::Hue => "Hue",
            BlendMode::Saturation => "Saturation",
            BlendMode::Color => "Color",
            BlendMode::Luminosity => "Luminosity",
        }
    }

    /// `CPDF_GeneralState::GetBlendType`
    pub fn get_blend_type(&self) -> BlendMode {
        self.ref_
            .as_ref()
            .map_or(BlendMode::Normal, |data| data.blend_type)
    }

    /// `CPDF_GeneralState::SetBlendType`
    pub fn set_blend_type(&mut self, blend_type: BlendMode) {
        if self.get_blend_type() != blend_type {
            self.get_private_copy().blend_type = blend_type;
        }
    }

    /// `CPDF_GeneralState::SetBlendMode`
    pub fn set_blend_mode(&mut self, mode: &ByteString) {
        self.get_private_copy().blend_type = get_blend_type_internal(mode);
    }

    /// `CPDF_GeneralState::GetFillAlpha`
    pub fn get_fill_alpha(&self) -> f32 {
        self.ref_.as_ref().map_or(1.0, |data| data.fill_alpha)
    }

    /// `CPDF_GeneralState::SetFillAlpha`
    pub fn set_fill_alpha(&mut self, alpha: f32) {
        if self.get_fill_alpha() != alpha {
            self.get_private_copy().fill_alpha = alpha;
        }
    }

    /// `CPDF_GeneralState::GetStrokeAlpha`
    pub fn get_stroke_alpha(&self) -> f32 {
        self.ref_.as_ref().map_or(1.0, |data| data.stroke_alpha)
    }

    /// `CPDF_GeneralState::SetStrokeAlpha`
    pub fn set_stroke_alpha(&mut self, alpha: f32) {
        if self.get_stroke_alpha() != alpha {
            self.get_private_copy().stroke_alpha = alpha;
        }
    }

    /// `CPDF_GeneralState::GetSoftMask`: the soft mask dictionary.
    pub fn get_soft_mask(&self) -> Option<Rc<Dictionary>> {
        self.ref_.as_ref()?.soft_mask.clone()
    }

    /// `CPDF_GeneralState::SetSoftMask`
    pub fn set_soft_mask(&mut self, dict: Option<Rc<Dictionary>>) {
        self.get_private_copy().soft_mask = dict;
    }

    /// `CPDF_GeneralState::GetSMaskMatrix`: the transformation matrix at
    /// the time the soft mask was set. `None` without data.
    pub fn get_smask_matrix(&self) -> Option<&Matrix> {
        self.ref_.as_ref().map(|data| &data.smask_matrix)
    }

    /// `CPDF_GeneralState::SetSMaskMatrix`
    pub fn set_smask_matrix(&mut self, matrix: &Matrix) {
        self.get_private_copy().smask_matrix = *matrix;
    }

    /// `CPDF_GeneralState::GetTR`: the transfer function as an object: a
    /// function or an array of them.
    pub fn get_tr(&self) -> Option<&Object> {
        self.ref_.as_ref()?.tr.as_ref()
    }

    /// `CPDF_GeneralState::SetTR`
    pub fn set_tr(&mut self, object: Option<Object>) {
        self.get_private_copy().tr = object;
    }

    /// `CPDF_GeneralState::GetTransferFunc`: the transfer function as the
    /// renderer left it here.
    pub fn get_transfer_func(&self) -> Option<Rc<TransferFunc>> {
        self.ref_.as_ref()?.transfer_func.borrow().clone()
    }

    /// `CPDF_GeneralState::SetTransferFunc`. The renderer calls it on
    /// objects of a page that is shared, hence `&self`. All that share the
    /// state get the function, which is right: they share
    /// [`get_tr`](Self::get_tr) too. Without data nothing happens.
    pub fn set_transfer_func(&self, func: Option<Rc<TransferFunc>>) {
        if let Some(data) = &self.ref_ {
            *data.transfer_func.borrow_mut() = func;
        }
    }

    /// `CPDF_GeneralState::GetFillOP`: overprinting for all but strokes.
    pub fn get_fill_op(&self) -> bool {
        self.ref_.as_ref().is_some_and(|data| data.fill_op)
    }

    /// `CPDF_GeneralState::SetFillOP`
    pub fn set_fill_op(&mut self, op: bool) {
        self.get_private_copy().fill_op = op;
    }

    /// `CPDF_GeneralState::GetStrokeOP`: overprinting for strokes.
    pub fn get_stroke_op(&self) -> bool {
        self.ref_.as_ref().is_some_and(|data| data.stroke_op)
    }

    /// `CPDF_GeneralState::SetStrokeOP`
    pub fn set_stroke_op(&mut self, op: bool) {
        self.get_private_copy().stroke_op = op;
    }

    /// `CPDF_GeneralState::GetOPMode`. (PDFium needs data here; without it
    /// this is 0.)
    pub fn get_op_mode(&self) -> i32 {
        self.ref_.as_ref().map_or(0, |data| data.opmode)
    }

    /// `CPDF_GeneralState::SetOPMode`
    pub fn set_op_mode(&mut self, mode: i32) {
        self.get_private_copy().opmode = mode;
    }

    /// `CPDF_GeneralState::SetBG`
    pub fn set_bg(&mut self, object: Option<Object>) {
        self.get_private_copy().bg = object;
    }

    /// `CPDF_GeneralState::SetUCR`
    pub fn set_ucr(&mut self, object: Option<Object>) {
        self.get_private_copy().ucr = object;
    }

    /// `CPDF_GeneralState::SetHT`
    pub fn set_ht(&mut self, object: Option<Object>) {
        self.get_private_copy().ht = object;
    }

    /// `CPDF_GeneralState::SetFlatness`
    pub fn set_flatness(&mut self, flatness: f32) {
        self.get_private_copy().flatness = flatness;
    }

    /// `CPDF_GeneralState::SetSmoothness`
    pub fn set_smoothness(&mut self, smoothness: f32) {
        self.get_private_copy().smoothness = smoothness;
    }

    /// `CPDF_GeneralState::GetStrokeAdjust`
    pub fn get_stroke_adjust(&self) -> bool {
        self.ref_.as_ref().is_some_and(|data| data.stroke_adjust)
    }

    /// `CPDF_GeneralState::SetStrokeAdjust`
    pub fn set_stroke_adjust(&mut self, adjust: bool) {
        self.get_private_copy().stroke_adjust = adjust;
    }

    /// `CPDF_GeneralState::SetAlphaSource`
    pub fn set_alpha_source(&mut self, source: bool) {
        self.get_private_copy().alpha_source = source;
    }

    /// `CPDF_GeneralState::SetTextKnockout`
    pub fn set_text_knockout(&mut self, knockout: bool) {
        self.get_private_copy().text_knockout = knockout;
    }

    /// `CPDF_GeneralState::AppendGraphicsResourceName`
    pub fn append_graphics_resource_name(&mut self, name: ByteString) {
        self.get_private_copy().graphics_resource_names.push(name);
    }

    /// `CPDF_GeneralState::GetGraphicsResourceNames`
    pub fn get_graphics_resource_names(&self) -> &[ByteString] {
        self.ref_
            .as_ref()
            .map_or(&[], |data| &data.graphics_resource_names)
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;

    #[test]
    fn defaults_without_data() {
        let state = GeneralState::new();
        assert!(!state.has_ref());
        assert_eq!(state.get_blend_type(), BlendMode::Normal);
        assert_eq!(state.get_fill_alpha(), 1.0);
        assert_eq!(state.get_stroke_alpha(), 1.0);
        assert!(state.get_soft_mask().is_none());
        assert!(state.get_smask_matrix().is_none());
        assert!(!state.get_fill_op() && !state.get_stroke_op());
        // Setting what is there does not make data.
        let mut state = state;
        state.set_fill_alpha(1.0);
        state.set_stroke_alpha(1.0);
        state.set_blend_type(BlendMode::Normal);
        assert!(!state.has_ref());
        state.set_fill_alpha(0.5);
        assert!(state.has_ref());
    }

    #[test]
    fn blend_modes() {
        for mode in BlendMode::ALL {
            let mut state = GeneralState::new();
            state.set_blend_type(mode);
            let name = state.get_blend_mode();
            let mut state = GeneralState::new();
            state.set_blend_mode(&name.into());
            assert_eq!(state.get_blend_type(), mode, "{name}");
        }
        let mut state = GeneralState::new();
        // Only the start of the name counts.
        state.set_blend_mode(&"Multitude".into());
        assert_eq!(state.get_blend_type(), BlendMode::Multiply);
        state.set_blend_mode(&"Compatible".into());
        assert_eq!(state.get_blend_type(), BlendMode::Normal);
        state.set_blend_mode(&"Hues".into());
        assert_eq!(state.get_blend_type(), BlendMode::Normal);
    }

    #[test]
    fn copies_are_independent() {
        let mut state = GeneralState::new();
        state.append_graphics_resource_name("GS0".into());
        state.set_fill_alpha(0.25);
        let copy = state.clone();
        state.set_fill_alpha(0.75);
        assert_eq!(copy.get_fill_alpha(), 0.25);
        assert_eq!(copy.get_graphics_resource_names(), ["GS0"]);
        // The copy that was made to be written to has no names.
        assert!(state.get_graphics_resource_names().is_empty());
    }
}
