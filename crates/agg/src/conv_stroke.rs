//----------------------------------------------------------------------------
// Anti-Grain Geometry - Version 2.3
// Copyright (C) 2002-2005 Maxim Shemanarev (http://www.antigrain.com)
//
// Permission to copy, use, modify, sell and distribute this software
// is granted provided this copyright notice appears in all copies.
// This software is provided "as is" without express or implied
// warranty, and with no claim as to its suitability for any purpose.
//
//----------------------------------------------------------------------------
// Contact: mcseem@antigrain.com
//          mcseemagg@yahoo.com
//          http://www.antigrain.com
//----------------------------------------------------------------------------
//
// Ported from PDFium: third_party/agg23/agg_conv_stroke.h

use crate::basics::VertexSource;
use crate::conv_adaptor_vcgen::{ConvAdaptorVcgen, Markers, NullMarkers};
use crate::math_stroke::{InnerJoin, LineCap, LineJoin};
use crate::vcgen_stroke::VcgenStroke;

/// `conv_stroke`: the outline of the stroke of a vertex source, itself a
/// vertex source.
///
/// `miter_limit_theta` and `shorten` are left out: PDFium's `vcgen_stroke`
/// declares the first without defining it and has no `shorten` at all, so
/// neither can be called there.
#[derive(Debug)]
pub struct ConvStroke<'a, VS: ?Sized, M = NullMarkers> {
    base: ConvAdaptorVcgen<'a, VS, VcgenStroke, M>,
}

impl<'a, VS: VertexSource + ?Sized, M: Markers> ConvStroke<'a, VS, M> {
    /// `conv_stroke::conv_stroke`
    pub fn new(vs: &'a mut VS) -> Self {
        Self {
            base: ConvAdaptorVcgen::new(vs),
        }
    }

    /// The `conv_adaptor_vcgen` this is derived from.
    pub fn base(&self) -> &ConvAdaptorVcgen<'a, VS, VcgenStroke, M> {
        &self.base
    }

    /// The `conv_adaptor_vcgen` this is derived from.
    pub fn base_mut(&mut self) -> &mut ConvAdaptorVcgen<'a, VS, VcgenStroke, M> {
        &mut self.base
    }

    /// `conv_stroke::line_cap(line_cap_e)`
    pub fn set_line_cap(&mut self, lc: LineCap) {
        self.base.generator_mut().set_line_cap(lc);
    }

    /// `conv_stroke::line_join(line_join_e)`
    pub fn set_line_join(&mut self, lj: LineJoin) {
        self.base.generator_mut().set_line_join(lj);
    }

    /// `conv_stroke::inner_join(inner_join_e)`
    pub fn set_inner_join(&mut self, ij: InnerJoin) {
        self.base.generator_mut().set_inner_join(ij);
    }

    /// `conv_stroke::line_cap()`
    pub fn line_cap(&self) -> LineCap {
        self.base.generator().line_cap()
    }

    /// `conv_stroke::line_join()`
    pub fn line_join(&self) -> LineJoin {
        self.base.generator().line_join()
    }

    /// `conv_stroke::inner_join()`
    pub fn inner_join(&self) -> InnerJoin {
        self.base.generator().inner_join()
    }

    /// `conv_stroke::width(float)`
    pub fn set_width(&mut self, w: f32) {
        self.base.generator_mut().set_width(w);
    }

    /// `conv_stroke::miter_limit(float)`
    pub fn set_miter_limit(&mut self, ml: f32) {
        self.base.generator_mut().set_miter_limit(ml);
    }

    /// `conv_stroke::inner_miter_limit(float)`
    pub fn set_inner_miter_limit(&mut self, ml: f32) {
        self.base.generator_mut().set_inner_miter_limit(ml);
    }

    /// `conv_stroke::approximation_scale(float)`
    pub fn set_approximation_scale(&mut self, approx_scale: f32) {
        self.base
            .generator_mut()
            .set_approximation_scale(approx_scale);
    }

    /// `conv_stroke::width()`
    pub fn width(&self) -> f32 {
        self.base.generator().width()
    }

    /// `conv_stroke::miter_limit()`
    pub fn miter_limit(&self) -> f32 {
        self.base.generator().miter_limit()
    }

    /// `conv_stroke::inner_miter_limit()`
    pub fn inner_miter_limit(&self) -> f32 {
        self.base.generator().inner_miter_limit()
    }

    /// `conv_stroke::approximation_scale()`
    pub fn approximation_scale(&self) -> f32 {
        self.base.generator().approximation_scale()
    }
}

impl<VS: VertexSource + ?Sized, M: Markers> VertexSource for ConvStroke<'_, VS, M> {
    /// `conv_adaptor_vcgen::rewind`
    fn rewind(&mut self, path_id: u32) {
        self.base.rewind(path_id);
    }

    /// `conv_adaptor_vcgen::vertex`
    fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32 {
        self.base.vertex(x, y)
    }
}
