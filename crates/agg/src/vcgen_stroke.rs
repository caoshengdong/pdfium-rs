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
// Ported from PDFium: third_party/agg23/agg_vcgen_stroke.h, agg_vcgen_stroke.cpp

use crate::array::PodDeque;
use crate::basics::{
    PATH_CMD_END_POLY, PATH_CMD_LINE_TO, PATH_CMD_MOVE_TO, PATH_CMD_STOP, PATH_FLAGS_CCW,
    PATH_FLAGS_CLOSE, PATH_FLAGS_CW, PATH_FLAGS_JR, PointType, get_close_flag, is_move_to, is_stop,
    is_vertex,
};
use crate::conv_adaptor_vcgen::Generator;
use crate::math_stroke::{InnerJoin, LineCap, LineJoin, stroke_calc_cap, stroke_calc_join};
use crate::vertex_sequence::{VertexDistCmd, VertexSequence};

/// `vcgen_stroke::status_e`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Initial,
    Ready,
    Cap1,
    Cap2,
    Outline1,
    CloseFirst,
    Outline2,
    OutVertices,
    EndPoly1,
    EndPoly2,
    Stop,
}

/// `vcgen_stroke::vertex_storage`
pub type VertexStorage = VertexSequence<VertexDistCmd, 6>;
/// `vcgen_stroke::coord_storage`
pub type CoordStorage = PodDeque<PointType, 6>;

/// `vcgen_stroke`: makes the outline of a stroke from the vertices of one
/// figure of a path.
#[derive(Debug, Clone)]
pub struct VcgenStroke {
    src_vertices: VertexStorage,
    out_vertices: CoordStorage,
    width: f32,
    miter_limit: f32,
    inner_miter_limit: f32,
    approx_scale: f32,
    line_cap: LineCap,
    line_join: LineJoin,
    inner_join: InnerJoin,
    closed: u32,
    status: Status,
    prev_status: Status,
    src_vertex: u32,
    out_vertex: u32,
}

impl Default for VcgenStroke {
    fn default() -> Self {
        Self::new()
    }
}

impl VcgenStroke {
    /// `vcgen_stroke::vcgen_stroke`
    pub const fn new() -> Self {
        Self {
            src_vertices: VertexSequence::new(),
            out_vertices: PodDeque::new(),
            width: 0.5,
            miter_limit: 4.0 * 1.0,
            inner_miter_limit: 1.0 + 1.0 / 100.0,
            approx_scale: 1.0,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            inner_join: InnerJoin::Miter,
            closed: 0,
            status: Status::Initial,
            // Not initialized by the original.
            prev_status: Status::Initial,
            src_vertex: 0,
            out_vertex: 0,
        }
    }

    /// `vcgen_stroke::line_cap(line_cap_e)`
    pub fn set_line_cap(&mut self, lc: LineCap) {
        self.line_cap = lc;
    }

    /// `vcgen_stroke::line_join(line_join_e)`
    pub fn set_line_join(&mut self, lj: LineJoin) {
        self.line_join = lj;
    }

    /// `vcgen_stroke::inner_join(inner_join_e)`
    pub fn set_inner_join(&mut self, ij: InnerJoin) {
        self.inner_join = ij;
    }

    /// `vcgen_stroke::line_cap()`
    pub fn line_cap(&self) -> LineCap {
        self.line_cap
    }

    /// `vcgen_stroke::line_join()`
    pub fn line_join(&self) -> LineJoin {
        self.line_join
    }

    /// `vcgen_stroke::inner_join()`
    pub fn inner_join(&self) -> InnerJoin {
        self.inner_join
    }

    /// `vcgen_stroke::width(float)`
    pub fn set_width(&mut self, w: f32) {
        self.width = w / 2.0;
    }

    /// `vcgen_stroke::miter_limit(float)`
    pub fn set_miter_limit(&mut self, ml: f32) {
        self.miter_limit = ml;
    }

    /// `vcgen_stroke::inner_miter_limit(float)`
    pub fn set_inner_miter_limit(&mut self, ml: f32) {
        self.inner_miter_limit = ml;
    }

    /// `vcgen_stroke::approximation_scale(float)`
    pub fn set_approximation_scale(&mut self, approx_scale: f32) {
        self.approx_scale = approx_scale;
    }

    /// `vcgen_stroke::width()`
    pub fn width(&self) -> f32 {
        self.width * 2.0
    }

    /// `vcgen_stroke::miter_limit()`
    pub fn miter_limit(&self) -> f32 {
        self.miter_limit
    }

    /// `vcgen_stroke::inner_miter_limit()`
    pub fn inner_miter_limit(&self) -> f32 {
        self.inner_miter_limit
    }

    /// `vcgen_stroke::approximation_scale()`
    pub fn approximation_scale(&self) -> f32 {
        self.approx_scale
    }

    /// `vcgen_stroke::remove_all`
    pub fn remove_all(&mut self) {
        self.src_vertices.remove_all();
        self.closed = 0;
        self.status = Status::Initial;
    }

    /// `vcgen_stroke::add_vertex`
    pub fn add_vertex(&mut self, x: f32, y: f32, cmd: u32) {
        self.status = Status::Initial;
        if is_move_to(cmd) {
            self.src_vertices.modify_last(VertexDistCmd::new(x, y, cmd));
        } else if is_vertex(cmd) {
            self.src_vertices.add(VertexDistCmd::new(x, y, cmd));
        } else {
            self.closed = get_close_flag(cmd);
        }
    }

    /// `vcgen_stroke::rewind`
    pub fn rewind(&mut self, _path_id: u32) {
        if self.status == Status::Initial {
            self.src_vertices.close(self.closed != 0);
            if self.src_vertices.size() < 3 {
                self.closed = 0;
            }
        }
        self.status = Status::Ready;
        self.src_vertex = 0;
        self.out_vertex = 0;
    }

    /// The join of the vertex `m_src_vertex`: a vertex marked with
    /// `path_flags_jr` is joined with `miter_join_round`.
    fn cur_join(&self) -> LineJoin {
        if self.src_vertices.value_at(self.src_vertex).cmd & PATH_FLAGS_JR != 0 {
            LineJoin::MiterRound
        } else {
            self.line_join
        }
    }

    /// `vcgen_stroke::vertex`
    pub fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32 {
        let mut cmd = PATH_CMD_LINE_TO;
        while !is_stop(cmd) {
            match self.status {
                Status::Initial => {
                    // Falls through to `ready`, which `rewind` has made the
                    // status.
                    self.rewind(0);
                }
                Status::Ready => {
                    if self.src_vertices.size() < 2 + u32::from(self.closed != 0) {
                        cmd = PATH_CMD_STOP;
                    } else {
                        self.status = if self.closed != 0 {
                            Status::Outline1
                        } else {
                            Status::Cap1
                        };
                        cmd = PATH_CMD_MOVE_TO;
                        self.src_vertex = 0;
                        self.out_vertex = 0;
                    }
                }
                Status::Cap1 => {
                    let v0 = self.src_vertices.value_at(0);
                    let v1 = self.src_vertices.value_at(1);
                    stroke_calc_cap(
                        &mut self.out_vertices,
                        &v0.vertex_dist(),
                        &v1.vertex_dist(),
                        v0.dist,
                        self.line_cap,
                        self.width,
                        self.approx_scale,
                    );
                    self.src_vertex = 1;
                    self.prev_status = Status::Outline1;
                    self.status = Status::OutVertices;
                    self.out_vertex = 0;
                }
                Status::Cap2 => {
                    let size = self.src_vertices.size();
                    let v0 = self.src_vertices.value_at(size.wrapping_sub(1));
                    let v1 = self.src_vertices.value_at(size.wrapping_sub(2));
                    stroke_calc_cap(
                        &mut self.out_vertices,
                        &v0.vertex_dist(),
                        &v1.vertex_dist(),
                        v1.dist,
                        self.line_cap,
                        self.width,
                        self.approx_scale,
                    );
                    self.prev_status = Status::Outline2;
                    self.status = Status::OutVertices;
                    self.out_vertex = 0;
                }
                Status::Outline1 => {
                    if self.closed != 0 {
                        if self.src_vertex >= self.src_vertices.size() {
                            self.prev_status = Status::CloseFirst;
                            self.status = Status::EndPoly1;
                            continue;
                        }
                    } else if self.src_vertex >= self.src_vertices.size().wrapping_sub(1) {
                        self.status = Status::Cap2;
                        continue;
                    }
                    let curj = self.cur_join();
                    let prev = self.src_vertices.prev(self.src_vertex);
                    let curr = self.src_vertices.curr(self.src_vertex);
                    let next = self.src_vertices.next(self.src_vertex);
                    stroke_calc_join(
                        &mut self.out_vertices,
                        &prev.vertex_dist(),
                        &curr.vertex_dist(),
                        &next.vertex_dist(),
                        prev.dist,
                        curr.dist,
                        self.width,
                        curj,
                        self.inner_join,
                        self.miter_limit,
                        self.inner_miter_limit,
                        self.approx_scale,
                    );
                    self.src_vertex += 1;
                    self.prev_status = self.status;
                    self.status = Status::OutVertices;
                    self.out_vertex = 0;
                }
                Status::CloseFirst => {
                    // Falls through to `outline2`.
                    self.status = Status::Outline2;
                    cmd = PATH_CMD_MOVE_TO;
                }
                Status::Outline2 => {
                    if self.src_vertex <= u32::from(self.closed == 0) {
                        self.status = Status::EndPoly2;
                        self.prev_status = Status::Stop;
                        continue;
                    }
                    self.src_vertex -= 1;
                    let curj = self.cur_join();
                    let next = self.src_vertices.next(self.src_vertex);
                    let curr = self.src_vertices.curr(self.src_vertex);
                    let prev = self.src_vertices.prev(self.src_vertex);
                    stroke_calc_join(
                        &mut self.out_vertices,
                        &next.vertex_dist(),
                        &curr.vertex_dist(),
                        &prev.vertex_dist(),
                        curr.dist,
                        prev.dist,
                        self.width,
                        curj,
                        self.inner_join,
                        self.miter_limit,
                        self.inner_miter_limit,
                        self.approx_scale,
                    );
                    self.prev_status = self.status;
                    self.status = Status::OutVertices;
                    self.out_vertex = 0;
                }
                Status::OutVertices => {
                    if self.out_vertex >= self.out_vertices.size() {
                        self.status = self.prev_status;
                    } else {
                        let c = self.out_vertices.value_at(self.out_vertex);
                        self.out_vertex += 1;
                        *x = c.x;
                        *y = c.y;
                        return cmd;
                    }
                }
                Status::EndPoly1 => {
                    self.status = self.prev_status;
                    return PATH_CMD_END_POLY | PATH_FLAGS_CLOSE | PATH_FLAGS_CCW;
                }
                Status::EndPoly2 => {
                    self.status = self.prev_status;
                    return PATH_CMD_END_POLY | PATH_FLAGS_CLOSE | PATH_FLAGS_CW;
                }
                Status::Stop => {
                    cmd = PATH_CMD_STOP;
                }
            }
        }
        cmd
    }
}

impl Generator for VcgenStroke {
    fn remove_all(&mut self) {
        VcgenStroke::remove_all(self);
    }

    fn add_vertex(&mut self, x: f32, y: f32, cmd: u32) {
        VcgenStroke::add_vertex(self, x, y, cmd);
    }

    fn rewind(&mut self, path_id: u32) {
        VcgenStroke::rewind(self, path_id);
    }

    fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32 {
        VcgenStroke::vertex(self, x, y)
    }
}
