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
// vertex_sequence container and vertex_dist struct
//
//----------------------------------------------------------------------------
//
// Ported from PDFium: third_party/agg23/agg_vertex_sequence.h

use core::ops::{Deref, DerefMut};

use crate::array::PodDeque;
use crate::math::calc_distance;

/// What `vertex_sequence` asks of its elements: a position, the distance to
/// the next element, and the `operator()` that measures it.
pub trait DistVertex: Copy + Default {
    /// The member `x`.
    fn x(&self) -> f32;
    /// The member `y`.
    fn y(&self) -> f32;
    /// The member `dist`: the distance to the next vertex of the sequence.
    fn dist(&self) -> f32;
    /// Assigns the members `x` and `y`.
    fn set_xy(&mut self, x: f32, y: f32);
    /// `operator()`: stores the distance to `val` in `dist` and tells whether
    /// the two are far enough apart to be different vertices.
    fn measure(&mut self, val: &Self) -> bool;
}

/// `vertex_sequence`: a `pod_deque` that drops vertices coinciding with the
/// one before. The methods of the deque are reached through `Deref`; `add`
/// and `modify_last` are replaced, as in the original.
#[derive(Debug)]
pub struct VertexSequence<T, const S: u32 = 6> {
    base: PodDeque<T, S>,
}

impl<T: DistVertex, const S: u32> Clone for VertexSequence<T, S> {
    fn clone(&self) -> Self {
        Self {
            base: self.base.clone(),
        }
    }
}

impl<T: DistVertex, const S: u32> Default for VertexSequence<T, S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, const S: u32> Deref for VertexSequence<T, S> {
    type Target = PodDeque<T, S>;

    fn deref(&self) -> &Self::Target {
        &self.base
    }
}

impl<T, const S: u32> DerefMut for VertexSequence<T, S> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.base
    }
}

impl<T: DistVertex, const S: u32> VertexSequence<T, S> {
    /// An empty sequence.
    pub const fn new() -> Self {
        Self {
            base: PodDeque::new(),
        }
    }

    /// `(*this)[a]((*this)[b])`: measures from element `a` to element `b`.
    fn measure(&mut self, a: u32, b: u32) -> bool {
        let val = self.base.value_at(b);
        match self.base.get_mut(a) {
            Some(v) => v.measure(&val),
            None => false,
        }
    }

    /// `vertex_sequence::add`
    pub fn add(&mut self, val: T) {
        if self.base.size() > 1 {
            let size = self.base.size();
            if !self.measure(size - 2, size - 1) {
                self.base.remove_last();
            }
        }
        self.base.add(val);
    }

    /// `vertex_sequence::modify_last`
    pub fn modify_last(&mut self, val: T) {
        self.base.remove_last();
        self.add(val);
    }

    /// `vertex_sequence::close`
    pub fn close(&mut self, closed: bool) {
        while self.base.size() > 1 {
            let size = self.base.size();
            if self.measure(size - 2, size - 1) {
                break;
            }
            let t = self.base.value_at(size - 1);
            self.base.remove_last();
            self.modify_last(t);
        }
        if closed {
            while self.base.size() > 1 {
                let size = self.base.size();
                if self.measure(size - 1, 0) {
                    break;
                }
                self.base.remove_last();
            }
        }
    }
}

/// `vertex_dist_epsilon`
pub const VERTEX_DIST_EPSILON: f32 = 1e-14;

/// `vertex_dist`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VertexDist {
    pub x: f32,
    pub y: f32,
    pub dist: f32,
}

impl VertexDist {
    /// `vertex_dist::vertex_dist`
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y, dist: 0.0 }
    }
}

impl DistVertex for VertexDist {
    fn x(&self) -> f32 {
        self.x
    }

    fn y(&self) -> f32 {
        self.y
    }

    fn dist(&self) -> f32 {
        self.dist
    }

    fn set_xy(&mut self, x: f32, y: f32) {
        self.x = x;
        self.y = y;
    }

    /// `vertex_dist::operator()`
    fn measure(&mut self, val: &Self) -> bool {
        self.dist = calc_distance(self.x, self.y, val.x, val.y);
        self.dist > VERTEX_DIST_EPSILON
    }
}

/// `vertex_dist_cmd`: a `vertex_dist` with the path command it came with.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VertexDistCmd {
    pub x: f32,
    pub y: f32,
    pub dist: f32,
    pub cmd: u32,
}

impl VertexDistCmd {
    /// `vertex_dist_cmd::vertex_dist_cmd`
    pub const fn new(x: f32, y: f32, cmd: u32) -> Self {
        Self {
            x,
            y,
            dist: 0.0,
            cmd,
        }
    }

    /// The `vertex_dist` this is derived from.
    pub const fn vertex_dist(&self) -> VertexDist {
        VertexDist {
            x: self.x,
            y: self.y,
            dist: self.dist,
        }
    }
}

impl DistVertex for VertexDistCmd {
    fn x(&self) -> f32 {
        self.x
    }

    fn y(&self) -> f32 {
        self.y
    }

    fn dist(&self) -> f32 {
        self.dist
    }

    fn set_xy(&mut self, x: f32, y: f32) {
        self.x = x;
        self.y = y;
    }

    /// `vertex_dist::operator()`, inherited.
    fn measure(&mut self, val: &Self) -> bool {
        self.dist = calc_distance(self.x, self.y, val.x, val.y);
        self.dist > VERTEX_DIST_EPSILON
    }
}
