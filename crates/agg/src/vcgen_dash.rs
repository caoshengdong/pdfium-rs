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
// Ported from PDFium: third_party/agg23/agg_vcgen_dash.h, agg_vcgen_dash.cpp

use crate::basics::{
    PATH_CMD_LINE_TO, PATH_CMD_MOVE_TO, PATH_CMD_STOP, get_close_flag, is_move_to, is_stop,
    is_vertex,
};
use crate::conv_adaptor_vcgen::Generator;
use crate::shorten_path::shorten_path;
use crate::vertex_sequence::{VertexDist, VertexSequence};

/// `vcgen_dash::max_dashes`
const MAX_DASHES: usize = 32;

/// `vcgen_dash::status_e`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Initial,
    Ready,
    Polyline,
    Stop,
}

/// `vcgen_dash::vertex_storage`
pub type VertexStorage = VertexSequence<VertexDist, 6>;

/// `vcgen_dash`: cuts one figure of a path into dashes.
#[derive(Debug, Clone)]
pub struct VcgenDash {
    is_dash: bool,
    dashes: [f32; MAX_DASHES],
    total_dash_len: f32,
    num_dashes: u32,
    dash_start: f32,
    shorten: f32,
    curr_dash_start: f32,
    curr_dash: u32,
    curr_rest: f32,
    /// `m_v1`, as an index into `m_src_vertices`.
    v1: u32,
    /// `m_v2`, as an index into `m_src_vertices`.
    v2: u32,
    src_vertices: VertexStorage,
    closed: u32,
    status: Status,
    src_vertex: u32,
}

impl Default for VcgenDash {
    fn default() -> Self {
        Self::new()
    }
}

impl VcgenDash {
    /// `vcgen_dash::vcgen_dash`
    pub const fn new() -> Self {
        Self {
            is_dash: true,
            // Not initialized by the original.
            dashes: [0.0; MAX_DASHES],
            total_dash_len: 0.0,
            num_dashes: 0,
            dash_start: 0.0,
            shorten: 0.0,
            curr_dash_start: 0.0,
            curr_dash: 0,
            // Not initialized by the original.
            curr_rest: 0.0,
            v1: 0,
            v2: 0,
            src_vertices: VertexSequence::new(),
            closed: 0,
            status: Status::Initial,
            src_vertex: 0,
        }
    }

    /// `vcgen_dash::remove_all_dashes`
    pub fn remove_all_dashes(&mut self) {
        self.is_dash = true;
        self.total_dash_len = 0.0;
        self.num_dashes = 0;
        self.curr_dash_start = 0.0;
        self.curr_dash = 0;
    }

    /// `vcgen_dash::add_dash`: one more length of the pattern, dash and gap
    /// in turn; the 33rd and later ones are ignored.
    pub fn add_dash(&mut self, dash_len: f32) {
        if let Some(slot) = self.dashes.get_mut(self.num_dashes as usize) {
            self.total_dash_len += dash_len;
            *slot = dash_len;
            self.num_dashes += 1;
        }
    }

    /// `vcgen_dash::dash_start`: sets the phase of the pattern.
    ///
    /// The original ends the process with `CHECK_GT(m_total_dash_len, 0)` and
    /// `CHECK_GE(ds, 0)` when the pattern has no length or the phase is not a
    /// number. This returns false instead and changes nothing; a pattern of
    /// no length then draws nothing (see `vertex`).
    pub fn dash_start(&mut self, ds: f32) -> bool {
        // CHECK_GT(m_total_dash_len, 0), which a NaN fails as well.
        if self.total_dash_len.is_nan() || self.total_dash_len <= 0.0 {
            return false;
        }
        let mut ds = ds;
        // According to ISO 32000-2:2020 section 8.4.3.6:
        // If the dash phase is negative, it shall be incremented by twice the
        // sum of all lengths in the dash array until it is positive.
        if ds < 0.0 {
            let dash_len_sum = self.total_dash_len * 2.0;
            ds += (-ds / dash_len_sum).ceil() * dash_len_sum;
        }
        // CHECK_GE(ds, 0)
        if ds.is_nan() || ds < 0.0 {
            return false;
        }
        self.dash_start = ds;
        self.calc_dash_start(ds);
        true
    }

    /// `vcgen_dash::shorten(float)`
    pub fn set_shorten(&mut self, s: f32) {
        self.shorten = s;
    }

    /// `vcgen_dash::shorten()`, a double in the original.
    pub fn shorten(&self) -> f64 {
        f64::from(self.shorten)
    }

    /// `vcgen_dash::calc_dash_start`
    fn calc_dash_start(&mut self, ds: f32) {
        let mut ds = ds;
        let mut cycle_len = self.total_dash_len;
        if self.num_dashes % 2 == 1 {
            // An odd-sized dash array completes a full cycle only after two
            // passes. For example, [5 2 1] is treated as [5 on, 2 off, 1 on]
            // followed by [5 off, 2 on, 1 off]. This doubles the total length
            // of the pattern.
            cycle_len *= 2.0;
        }
        ds -= (ds / cycle_len).floor() * cycle_len;
        self.curr_dash = 0;
        self.curr_dash_start = 0.0;
        self.is_dash = true;
        while ds > 0.0 {
            let dash = self.cur_dash_len();
            if ds > dash {
                ds -= dash;
                self.to_next_dash();
                self.curr_dash_start = 0.0;
            } else {
                self.curr_dash_start = ds;
                ds = 0.0;
            }
        }
    }

    /// `m_dashes[m_curr_dash]`
    fn cur_dash_len(&self) -> f32 {
        self.dashes
            .get(self.curr_dash as usize)
            .copied()
            .unwrap_or(0.0)
    }

    /// `vcgen_dash::to_next_dash`
    // The name is that of the original.
    #[allow(clippy::wrong_self_convention)]
    fn to_next_dash(&mut self) {
        self.curr_dash += 1;
        if self.curr_dash >= self.num_dashes {
            self.curr_dash = 0;
        }
        self.is_dash = !self.is_dash;
    }

    /// `vcgen_dash::remove_all`
    pub fn remove_all(&mut self) {
        self.status = Status::Initial;
        self.src_vertices.remove_all();
        self.closed = 0;
    }

    /// `vcgen_dash::add_vertex`
    pub fn add_vertex(&mut self, x: f32, y: f32, cmd: u32) {
        self.status = Status::Initial;
        if is_move_to(cmd) {
            self.src_vertices.modify_last(VertexDist::new(x, y));
        } else if is_vertex(cmd) {
            self.src_vertices.add(VertexDist::new(x, y));
        } else {
            self.closed = get_close_flag(cmd);
        }
    }

    /// `vcgen_dash::rewind`
    pub fn rewind(&mut self, _path_id: u32) {
        if self.status == Status::Initial {
            self.src_vertices.close(self.closed != 0);
            shorten_path(&mut self.src_vertices, self.shorten, self.closed);
        }
        self.status = Status::Ready;
        self.src_vertex = 0;
    }

    /// `vcgen_dash::vertex`
    pub fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32 {
        let mut cmd = PATH_CMD_MOVE_TO;
        while !is_stop(cmd) {
            match self.status {
                Status::Initial => {
                    // Falls through to `ready`, which `rewind` has made the
                    // status.
                    self.rewind(0);
                }
                Status::Ready => {
                    if self.src_vertices.size() < 2 {
                        cmd = PATH_CMD_STOP;
                        continue;
                    }
                    // The original does not get here with a pattern of no
                    // length: its dash_start ends the process before, and
                    // without one it reads dashes that were never set or
                    // goes round here without end. Such a pattern draws
                    // nothing.
                    if self.num_dashes == 0 || self.total_dash_len <= 0.0 {
                        cmd = PATH_CMD_STOP;
                        continue;
                    }
                    self.status = Status::Polyline;
                    self.src_vertex = 1;
                    self.v1 = 0;
                    self.v2 = 1;
                    let v1 = self.src_vertices.value_at(self.v1);
                    self.curr_rest = v1.dist;
                    *x = v1.x;
                    *y = v1.y;
                    if self.dash_start >= 0.0 {
                        self.calc_dash_start(self.dash_start);
                    }
                    return PATH_CMD_MOVE_TO;
                }
                Status::Polyline => {
                    let dash_rest = self.cur_dash_len() - self.curr_dash_start;
                    let cmd = if self.is_dash {
                        PATH_CMD_LINE_TO
                    } else {
                        PATH_CMD_MOVE_TO
                    };
                    let v1 = self.src_vertices.value_at(self.v1);
                    let v2 = self.src_vertices.value_at(self.v2);
                    if self.curr_rest > dash_rest {
                        self.curr_rest -= dash_rest;
                        self.to_next_dash();
                        self.curr_dash_start = 0.0;
                        *x = v2.x - (v2.x - v1.x) * self.curr_rest / v1.dist;
                        *y = v2.y - (v2.y - v1.y) * self.curr_rest / v1.dist;
                    } else {
                        self.curr_dash_start += self.curr_rest;
                        *x = v2.x;
                        *y = v2.y;
                        self.src_vertex += 1;
                        self.v1 = self.v2;
                        self.curr_rest = v2.dist;
                        let size = self.src_vertices.size();
                        if self.closed != 0 {
                            if self.src_vertex > size {
                                self.status = Status::Stop;
                            } else {
                                self.v2 = if self.src_vertex >= size {
                                    0
                                } else {
                                    self.src_vertex
                                };
                            }
                        } else if self.src_vertex >= size {
                            self.status = Status::Stop;
                        } else {
                            self.v2 = self.src_vertex;
                        }
                    }
                    return cmd;
                }
                Status::Stop => {
                    cmd = PATH_CMD_STOP;
                }
            }
        }
        PATH_CMD_STOP
    }
}

impl Generator for VcgenDash {
    fn remove_all(&mut self) {
        VcgenDash::remove_all(self);
    }

    fn add_vertex(&mut self, x: f32, y: f32, cmd: u32) {
        VcgenDash::add_vertex(self, x, y, cmd);
    }

    fn rewind(&mut self, path_id: u32) {
        VcgenDash::rewind(self, path_id);
    }

    fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32 {
        VcgenDash::vertex(self, x, y)
    }
}
