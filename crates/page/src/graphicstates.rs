// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_graphicstates.cpp, cpdf_graphicstates.h

//! `CPDF_GraphicStates`: the parts of the graphics state that a page object
//! keeps.

use fxge::graphstate::GraphState;

use crate::clippath::ClipPath;
use crate::colorstate::ColorState;
use crate::generalstate::GeneralState;
use crate::textstate::TextState;

/// `CPDF_GraphicStates`. Copying it shares the five parts; each is copied
/// when it is written to.
#[derive(Debug, Clone, Default)]
pub struct GraphicStates {
    clip_path: ClipPath,
    graph_state: GraphState,
    color_state: ColorState,
    text_state: TextState,
    general_state: GeneralState,
}

impl GraphicStates {
    /// `CPDF_GraphicStates()`
    pub fn new() -> Self {
        Self::default()
    }

    /// `CPDF_GraphicStates::SetDefaultStates`: black for both colours.
    pub fn set_default_states(&mut self) {
        self.color_state.emplace();
        self.color_state.set_default();
    }

    /// `CPDF_GraphicStates::clip_path`
    pub fn clip_path(&self) -> &ClipPath {
        &self.clip_path
    }

    /// `CPDF_GraphicStates::mutable_clip_path`
    pub fn mutable_clip_path(&mut self) -> &mut ClipPath {
        &mut self.clip_path
    }

    /// `CPDF_GraphicStates::graph_state`
    pub fn graph_state(&self) -> &GraphState {
        &self.graph_state
    }

    /// `CPDF_GraphicStates::mutable_graph_state`
    pub fn mutable_graph_state(&mut self) -> &mut GraphState {
        &mut self.graph_state
    }

    /// `CPDF_GraphicStates::color_state`
    pub fn color_state(&self) -> &ColorState {
        &self.color_state
    }

    /// `CPDF_GraphicStates::mutable_color_state`
    pub fn mutable_color_state(&mut self) -> &mut ColorState {
        &mut self.color_state
    }

    /// `CPDF_GraphicStates::text_state`
    pub fn text_state(&self) -> &TextState {
        &self.text_state
    }

    /// `CPDF_GraphicStates::mutable_text_state`
    pub fn mutable_text_state(&mut self) -> &mut TextState {
        &mut self.text_state
    }

    /// `CPDF_GraphicStates::general_state`
    pub fn general_state(&self) -> &GeneralState {
        &self.general_state
    }

    /// `CPDF_GraphicStates::mutable_general_state`
    pub fn mutable_general_state(&mut self) -> &mut GeneralState {
        &mut self.general_state
    }
}
