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
// Ported from PDFium: third_party/agg23/agg_conv_adaptor_vcgen.h

use crate::basics::{
    PATH_CMD_LINE_TO, PATH_CMD_MOVE_TO, PATH_CMD_STOP, VertexSource, is_end_poly, is_move_to,
    is_stop, is_vertex,
};

/// The `Generator` concept of `conv_adaptor_vcgen`: `vcgen_stroke` and
/// `vcgen_dash`. It is given the vertices of one figure and then read as a
/// vertex source.
pub trait Generator: Default {
    /// `remove_all`
    fn remove_all(&mut self);
    /// `add_vertex`
    fn add_vertex(&mut self, x: f32, y: f32, cmd: u32);
    /// `rewind`
    fn rewind(&mut self, path_id: u32);
    /// `vertex`
    fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32;
}

/// The `Markers` concept of `conv_adaptor_vcgen`.
pub trait Markers: Default {
    /// `remove_all`
    fn remove_all(&mut self);
    /// `add_vertex`
    fn add_vertex(&mut self, x: f32, y: f32, cmd: u32);
    /// `prepare_src`
    fn prepare_src(&mut self);
    /// `rewind`
    fn rewind(&mut self, path_id: u32);
    /// `vertex`
    fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32;
}

/// `null_markers`
#[derive(Debug, Clone, Copy, Default)]
pub struct NullMarkers;

impl Markers for NullMarkers {
    fn remove_all(&mut self) {}

    fn add_vertex(&mut self, _x: f32, _y: f32, _cmd: u32) {}

    fn prepare_src(&mut self) {}

    fn rewind(&mut self, _path_id: u32) {}

    fn vertex(&mut self, _x: &mut f32, _y: &mut f32) -> u32 {
        PATH_CMD_STOP
    }
}

/// `conv_adaptor_vcgen::status`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Initial,
    Accumulate,
    Generate,
}

/// `conv_adaptor_vcgen`: reads a vertex source figure by figure, hands each
/// figure to the generator, and is the vertex source of what the generator
/// makes of it.
#[derive(Debug)]
pub struct ConvAdaptorVcgen<'a, VS: ?Sized, G, M = NullMarkers> {
    source: &'a mut VS,
    generator: G,
    markers: M,
    status: Status,
    last_cmd: u32,
    start_x: f32,
    start_y: f32,
}

impl<'a, VS: VertexSource + ?Sized, G: Generator, M: Markers> ConvAdaptorVcgen<'a, VS, G, M> {
    /// `conv_adaptor_vcgen::conv_adaptor_vcgen`
    pub fn new(source: &'a mut VS) -> Self {
        Self {
            source,
            generator: G::default(),
            markers: M::default(),
            status: Status::Initial,
            // Not initialized by the original.
            last_cmd: PATH_CMD_STOP,
            start_x: 0.0,
            start_y: 0.0,
        }
    }

    /// `conv_adaptor_vcgen::set_source`
    pub fn set_source(&mut self, source: &'a mut VS) {
        self.source = source;
    }

    /// `conv_adaptor_vcgen::generator`
    pub fn generator(&self) -> &G {
        &self.generator
    }

    /// `conv_adaptor_vcgen::generator`
    pub fn generator_mut(&mut self) -> &mut G {
        &mut self.generator
    }

    /// `conv_adaptor_vcgen::markers`
    pub fn markers(&self) -> &M {
        &self.markers
    }

    /// `conv_adaptor_vcgen::markers`
    pub fn markers_mut(&mut self) -> &mut M {
        &mut self.markers
    }
}

impl<VS: VertexSource + ?Sized, G: Generator, M: Markers> VertexSource
    for ConvAdaptorVcgen<'_, VS, G, M>
{
    /// `conv_adaptor_vcgen::rewind`
    fn rewind(&mut self, path_id: u32) {
        self.source.rewind(path_id);
        self.status = Status::Initial;
    }

    /// `conv_adaptor_vcgen::vertex`
    fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32 {
        let mut cmd;
        loop {
            match self.status {
                Status::Initial => {
                    self.markers.remove_all();
                    self.last_cmd = self.source.vertex(&mut self.start_x, &mut self.start_y);
                    // Falls through to `accumulate`.
                    self.status = Status::Accumulate;
                }
                Status::Accumulate => {
                    if is_stop(self.last_cmd) {
                        return PATH_CMD_STOP;
                    }
                    self.generator.remove_all();
                    self.generator
                        .add_vertex(self.start_x, self.start_y, PATH_CMD_MOVE_TO);
                    self.markers
                        .add_vertex(self.start_x, self.start_y, PATH_CMD_MOVE_TO);
                    loop {
                        cmd = self.source.vertex(x, y);
                        if is_vertex(cmd) {
                            self.last_cmd = cmd;
                            if is_move_to(cmd) {
                                self.start_x = *x;
                                self.start_y = *y;
                                break;
                            }
                            self.generator.add_vertex(*x, *y, cmd);
                            self.markers.add_vertex(*x, *y, PATH_CMD_LINE_TO);
                        } else {
                            if is_stop(cmd) {
                                self.last_cmd = PATH_CMD_STOP;
                                break;
                            }
                            if is_end_poly(cmd) {
                                self.generator.add_vertex(*x, *y, cmd);
                                break;
                            }
                        }
                    }
                    self.generator.rewind(0);
                    // Falls through to `generate`.
                    self.status = Status::Generate;
                }
                Status::Generate => {
                    cmd = self.generator.vertex(x, y);
                    if is_stop(cmd) {
                        self.status = Status::Accumulate;
                    } else {
                        return cmd;
                    }
                }
            }
        }
    }
}
