// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/cfx_graphstatedata.cpp, cfx_graphstatedata.h,
// cfx_graphstate.cpp, cfx_graphstate.h

//! `CFX_GraphStateData`, how a line is stroked, and `CFX_GraphState`, a
//! shared copy of it that is copied when it is written to.

use std::rc::Rc;

/// `CFX_GraphStateData::LineCap`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum LineCap {
    /// `kButt`
    #[default]
    Butt = 0,
    /// `kRound`
    Round = 1,
    /// `kSquare`
    Square = 2,
}

/// `CFX_GraphStateData::LineJoin`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum LineJoin {
    /// `kMiter`
    #[default]
    Miter = 0,
    /// `kRound`
    Round = 1,
    /// `kBevel`
    Bevel = 2,
}

/// `CFX_GraphStateData`
#[derive(Clone, Debug, PartialEq)]
pub struct GraphStateData {
    line_cap: LineCap,
    line_join: LineJoin,
    miter_limit: f32,
    line_width: f32,
    dash_phase: f32,
    dash_array: Vec<f32>,
}

impl Default for GraphStateData {
    fn default() -> Self {
        Self {
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            miter_limit: 10.0,
            line_width: 1.0,
            dash_phase: 0.0,
            dash_array: Vec::new(),
        }
    }
}

impl GraphStateData {
    /// `CFX_GraphStateData::CFX_GraphStateData`
    pub fn new() -> Self {
        Self::default()
    }

    /// `line_cap`
    pub fn line_cap(&self) -> LineCap {
        self.line_cap
    }

    /// `set_line_cap`
    pub fn set_line_cap(&mut self, line_cap: LineCap) {
        self.line_cap = line_cap;
    }

    /// `line_join`
    pub fn line_join(&self) -> LineJoin {
        self.line_join
    }

    /// `set_line_join`
    pub fn set_line_join(&mut self, line_join: LineJoin) {
        self.line_join = line_join;
    }

    /// `miter_limit`
    pub fn miter_limit(&self) -> f32 {
        self.miter_limit
    }

    /// `set_miter_limit`
    pub fn set_miter_limit(&mut self, miter_limit: f32) {
        self.miter_limit = miter_limit;
    }

    /// `line_width`
    pub fn line_width(&self) -> f32 {
        self.line_width
    }

    /// `set_line_width`
    pub fn set_line_width(&mut self, line_width: f32) {
        self.line_width = line_width;
    }

    /// `dash_phase`
    pub fn dash_phase(&self) -> f32 {
        self.dash_phase
    }

    /// `set_dash_phase`
    pub fn set_dash_phase(&mut self, dash_phase: f32) {
        self.dash_phase = dash_phase;
    }

    /// `dash_array`
    pub fn dash_array(&self) -> &[f32] {
        &self.dash_array
    }

    /// `set_dash_array`
    pub fn set_dash_array(&mut self, dash_array: Vec<f32>) {
        self.dash_array = dash_array;
    }
}

/// `CFX_GraphState`: a `SharedCopyOnWrite<CFX_RetainableGraphStateData>`.
/// Copies share the data until one of them is written to.
#[derive(Clone, Debug, Default)]
pub struct GraphState {
    data: Option<Rc<GraphStateData>>,
}

impl GraphState {
    /// `CFX_GraphState::CFX_GraphState`: a graph state without data.
    pub fn new() -> Self {
        Self::default()
    }

    /// `Emplace`: gives the graph state new default data.
    pub fn emplace(&mut self) {
        self.data = Some(Rc::new(GraphStateData::default()));
    }

    /// `ref_.GetPrivateCopy()`
    fn private_copy(&mut self) -> &mut GraphStateData {
        Rc::make_mut(
            self.data
                .get_or_insert_with(|| Rc::new(GraphStateData::default())),
        )
    }

    /// `SetLineDash`
    pub fn set_line_dash(&mut self, dashes: Vec<f32>, phase: f32) {
        let data = self.private_copy();
        data.set_dash_phase(phase);
        data.set_dash_array(dashes);
    }

    /// `SetLineDashPhase`
    pub fn set_line_dash_phase(&mut self, phase: f32) {
        self.private_copy().set_dash_phase(phase);
    }

    /// `GetLineDashArray`
    pub fn line_dash_array(&self) -> Vec<f32> {
        self.data
            .as_ref()
            .map(|d| d.dash_array().to_vec())
            .unwrap_or_default()
    }

    /// `GetLineDashSize`
    pub fn line_dash_size(&self) -> usize {
        self.data.as_ref().map_or(0, |d| d.dash_array().len())
    }

    /// `GetLineDashPhase`. Without data it is 1, as in the original.
    pub fn line_dash_phase(&self) -> f32 {
        self.data.as_ref().map_or(1.0, |d| d.dash_phase())
    }

    /// `GetLineWidth`
    pub fn line_width(&self) -> f32 {
        self.data.as_ref().map_or(1.0, |d| d.line_width())
    }

    /// `SetLineWidth`
    pub fn set_line_width(&mut self, width: f32) {
        self.private_copy().set_line_width(width);
    }

    /// `GetLineCap`
    pub fn line_cap(&self) -> LineCap {
        self.data.as_ref().map_or(LineCap::Butt, |d| d.line_cap())
    }

    /// `SetLineCap`
    pub fn set_line_cap(&mut self, cap: LineCap) {
        self.private_copy().set_line_cap(cap);
    }

    /// `GetLineJoin`
    pub fn line_join(&self) -> LineJoin {
        self.data
            .as_ref()
            .map_or(LineJoin::Miter, |d| d.line_join())
    }

    /// `SetLineJoin`
    pub fn set_line_join(&mut self, join: LineJoin) {
        self.private_copy().set_line_join(join);
    }

    /// `GetMiterLimit`
    pub fn miter_limit(&self) -> f32 {
        self.data.as_ref().map_or(10.0, |d| d.miter_limit())
    }

    /// `SetMiterLimit`
    pub fn set_miter_limit(&mut self, limit: f32) {
        self.private_copy().set_miter_limit(limit);
    }

    /// `GetObject`
    pub fn object(&self) -> Option<&GraphStateData> {
        self.data.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_without_data() {
        let state = GraphState::new();
        assert!(state.object().is_none());
        assert_eq!(state.line_width(), 1.0);
        assert_eq!(state.miter_limit(), 10.0);
        assert_eq!(state.line_dash_phase(), 1.0);
        assert_eq!(state.line_dash_size(), 0);
        assert_eq!(state.line_cap(), LineCap::Butt);
        assert_eq!(state.line_join(), LineJoin::Miter);
    }

    #[test]
    fn copy_on_write() {
        let mut a = GraphState::new();
        a.emplace();
        assert_eq!(a.line_dash_phase(), 0.0);
        a.set_line_width(3.0);
        let b = a.clone();
        a.set_line_dash(vec![1.0, 2.0], 0.5);
        a.set_line_cap(LineCap::Round);
        assert_eq!(b.line_width(), 3.0);
        assert_eq!(b.line_dash_size(), 0);
        assert_eq!(b.line_cap(), LineCap::Butt);
        assert_eq!(a.line_dash_array(), vec![1.0, 2.0]);
        assert_eq!(a.line_dash_phase(), 0.5);
        assert_eq!(a.line_width(), 3.0);
    }
}
