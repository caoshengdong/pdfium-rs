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
// Ported from PDFium: third_party/agg23/agg_conv_dash.h

use crate::basics::VertexSource;
use crate::conv_adaptor_vcgen::{ConvAdaptorVcgen, Markers, NullMarkers};
use crate::vcgen_dash::VcgenDash;

/// `conv_dash`: a vertex source cut into dashes, itself a vertex source.
#[derive(Debug)]
pub struct ConvDash<'a, VS: ?Sized, M = NullMarkers> {
    base: ConvAdaptorVcgen<'a, VS, VcgenDash, M>,
}

impl<'a, VS: VertexSource + ?Sized, M: Markers> ConvDash<'a, VS, M> {
    /// `conv_dash::conv_dash`
    pub fn new(vs: &'a mut VS) -> Self {
        Self {
            base: ConvAdaptorVcgen::new(vs),
        }
    }

    /// The `conv_adaptor_vcgen` this is derived from.
    pub fn base(&self) -> &ConvAdaptorVcgen<'a, VS, VcgenDash, M> {
        &self.base
    }

    /// The `conv_adaptor_vcgen` this is derived from.
    pub fn base_mut(&mut self) -> &mut ConvAdaptorVcgen<'a, VS, VcgenDash, M> {
        &mut self.base
    }

    /// `conv_dash::remove_all_dashes`
    pub fn remove_all_dashes(&mut self) {
        self.base.generator_mut().remove_all_dashes();
    }

    /// `conv_dash::add_dash`
    pub fn add_dash(&mut self, dash_len: f32) {
        self.base.generator_mut().add_dash(dash_len);
    }

    /// `conv_dash::dash_start`: false where the original ends the process,
    /// see `VcgenDash::dash_start`.
    pub fn dash_start(&mut self, ds: f32) -> bool {
        self.base.generator_mut().dash_start(ds)
    }

    /// `conv_dash::shorten(float)`
    pub fn set_shorten(&mut self, s: f32) {
        self.base.generator_mut().set_shorten(s);
    }

    /// `conv_dash::shorten()`
    pub fn shorten(&self) -> f64 {
        self.base.generator().shorten()
    }
}

impl<VS: VertexSource + ?Sized, M: Markers> VertexSource for ConvDash<'_, VS, M> {
    /// `conv_adaptor_vcgen::rewind`
    fn rewind(&mut self, path_id: u32) {
        self.base.rewind(path_id);
    }

    /// `conv_adaptor_vcgen::vertex`
    fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32 {
        self.base.vertex(x, y)
    }
}
