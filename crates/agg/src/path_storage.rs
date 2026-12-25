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
// Ported from PDFium: third_party/agg23/agg_path_storage.h, agg_path_storage.cpp

use crate::basics::{
    PATH_CMD_CURVE4, PATH_CMD_END_POLY, PATH_CMD_LINE_TO, PATH_CMD_MOVE_TO, PATH_CMD_STOP,
    PATH_FLAGS_CLOSE, PATH_FLAGS_JR, VertexSource, is_move_to, is_stop, is_vertex,
};

/// `path_storage`: the vertices of a path with their commands. The original
/// keeps them in blocks of 256; nothing depends on that, so they are in one
/// vector each here. A command is stored in one byte.
#[derive(Debug, Default)]
pub struct PathStorage {
    /// `m_coord_blocks`: x and y of each vertex in turn.
    coords: Vec<f32>,
    /// `m_cmd_blocks`; its length is `m_total_vertices`.
    cmds: Vec<u8>,
    iterator: u32,
}

impl PathStorage {
    /// `path_storage::path_storage`
    pub const fn new() -> Self {
        Self {
            coords: Vec::new(),
            cmds: Vec::new(),
            iterator: 0,
        }
    }

    /// `path_storage::last_vertex`
    pub fn last_vertex(&self, x: &mut f32, y: &mut f32) -> u32 {
        let total = self.total_vertices();
        if total != 0 {
            return self.vertex_at(total - 1, x, y);
        }
        PATH_CMD_STOP
    }

    /// `path_storage::prev_vertex`
    pub fn prev_vertex(&self, x: &mut f32, y: &mut f32) -> u32 {
        let total = self.total_vertices();
        if total > 1 {
            return self.vertex_at(total - 2, x, y);
        }
        PATH_CMD_STOP
    }

    /// `path_storage::move_to`
    pub fn move_to(&mut self, x: f32, y: f32) {
        self.add_vertex(x, y, PATH_CMD_MOVE_TO);
    }

    /// `path_storage::line_to`
    pub fn line_to(&mut self, x: f32, y: f32) {
        self.add_vertex(x, y, PATH_CMD_LINE_TO);
    }

    /// `path_storage::curve4`: stores the control points and the end point
    /// as they are, each with `path_cmd_curve4`.
    pub fn curve4(
        &mut self,
        x_ctrl1: f32,
        y_ctrl1: f32,
        x_ctrl2: f32,
        y_ctrl2: f32,
        x_to: f32,
        y_to: f32,
    ) {
        self.add_vertex(x_ctrl1, y_ctrl1, PATH_CMD_CURVE4);
        self.add_vertex(x_ctrl2, y_ctrl2, PATH_CMD_CURVE4);
        self.add_vertex(x_to, y_to, PATH_CMD_CURVE4);
    }

    /// `path_storage::add_path`: appends the vertices of `vs`. With
    /// `solid_path` (the default of the original) a `move_to` that is not the
    /// first vertex of this path becomes a `line_to`.
    pub fn add_path<VS: VertexSource + ?Sized>(
        &mut self,
        vs: &mut VS,
        path_id: u32,
        solid_path: bool,
    ) {
        let mut x = 0.0;
        let mut y = 0.0;
        vs.rewind(path_id);
        loop {
            let mut cmd = vs.vertex(&mut x, &mut y);
            if is_stop(cmd) {
                break;
            }
            if is_move_to(cmd) && solid_path && self.total_vertices() != 0 {
                cmd = PATH_CMD_LINE_TO;
            }
            self.add_vertex(x, y, cmd);
        }
    }

    /// `path_storage::total_vertices`
    pub fn total_vertices(&self) -> u32 {
        self.cmds.len() as u32
    }

    /// `path_storage::vertex(unsigned idx, float* x, float* y)`. Out of range,
    /// where the original reads memory it does not own, this is a stop.
    pub fn vertex_at(&self, idx: u32, x: &mut f32, y: &mut f32) -> u32 {
        let i = idx as usize;
        match (
            self.coords.get(i * 2),
            self.coords.get(i * 2 + 1),
            self.cmds.get(i),
        ) {
            (Some(&vx), Some(&vy), Some(&cmd)) => {
                *x = vx;
                *y = vy;
                u32::from(cmd)
            }
            _ => PATH_CMD_STOP,
        }
    }

    /// `path_storage::command`; a stop out of range.
    pub fn command(&self, idx: u32) -> u32 {
        self.cmds
            .get(idx as usize)
            .map_or(PATH_CMD_STOP, |&c| u32::from(c))
    }

    /// `path_storage::getflag`
    pub fn getflag(&self, idx: u32) -> u32 {
        self.command(idx) & PATH_FLAGS_JR
    }

    /// `path_storage::add_vertex`: the command is cut to a byte.
    pub fn add_vertex(&mut self, x: f32, y: f32, cmd: u32) {
        self.cmds.push(cmd as u8);
        self.coords.push(x);
        self.coords.push(y);
    }

    /// `path_storage::end_poly`: closes the figure, unless the path is empty
    /// or already ends with something that is not a vertex.
    pub fn end_poly(&mut self) {
        let total = self.total_vertices();
        if total != 0 && is_vertex(self.command(total - 1)) {
            self.add_vertex(0.0, 0.0, PATH_CMD_END_POLY | PATH_FLAGS_CLOSE);
        }
    }

    /// `path_storage::vertex_source`: a reader of this path that keeps its
    /// own position.
    pub fn vertex_source(&self) -> PathStorageVertexSource<'_> {
        PathStorageVertexSource::new(self)
    }
}

impl VertexSource for PathStorage {
    /// `path_storage::rewind`
    fn rewind(&mut self, path_id: u32) {
        self.iterator = path_id;
    }

    /// `path_storage::vertex(float* x, float* y)`
    fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32 {
        if self.iterator >= self.total_vertices() {
            return PATH_CMD_STOP;
        }
        let idx = self.iterator;
        self.iterator += 1;
        self.vertex_at(idx, x, y)
    }
}

/// `path_storage::vertex_source`
#[derive(Debug, Clone)]
pub struct PathStorageVertexSource<'a> {
    path: &'a PathStorage,
    vertex_idx: u32,
}

impl<'a> PathStorageVertexSource<'a> {
    /// `path_storage::vertex_source::vertex_source(const path_storage&)`
    pub const fn new(p: &'a PathStorage) -> Self {
        Self {
            path: p,
            vertex_idx: 0,
        }
    }
}

impl VertexSource for PathStorageVertexSource<'_> {
    /// `path_storage::vertex_source::rewind`
    fn rewind(&mut self, path_id: u32) {
        self.vertex_idx = path_id;
    }

    /// `path_storage::vertex_source::vertex`
    fn vertex(&mut self, x: &mut f32, y: &mut f32) -> u32 {
        if self.vertex_idx < self.path.total_vertices() {
            let idx = self.vertex_idx;
            self.vertex_idx += 1;
            self.path.vertex_at(idx, x, y)
        } else {
            PATH_CMD_STOP
        }
    }
}
