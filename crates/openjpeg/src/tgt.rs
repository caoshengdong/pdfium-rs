// The copyright in this software is being made available under the 2-clauses
// BSD License, included below. This software may be subject to other third
// party and contributor rights, including patent rights, and no such rights
// are granted under this license.
//
// Copyright (c) 2002-2014, Universite catholique de Louvain (UCL), Belgium
// Copyright (c) 2002-2014, Professor Benoit Macq
// Copyright (c) 2001-2003, David Janssens
// Copyright (c) 2002-2003, Yannick Verschueren
// Copyright (c) 2003-2007, Francois-Olivier Devaux
// Copyright (c) 2003-2014, Antonin Descampe
// Copyright (c) 2005, Herve Drolon, FreeImage Team
// Copyright (c) 2008, 2011-2012, Centre National d'Etudes Spatiales (CNES), FR
// Copyright (c) 2012, CS Systemes d'Information, France
// Copyright (c) 2008, Jerome Fimes, Communications & Systemes <jerome.fimes@c-s.fr>
// Copyright (c) 2011-2012, Centre National d'Etudes Spatiales (CNES), France
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice, this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS `AS IS'
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED.  IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Ported from PDFium: third_party/libopenjpeg/src/tgt.c
// Ported from PDFium: third_party/libopenjpeg/src/tgt.h

//! Tag trees.

use crate::bio::Bio;
use crate::intmath::allocation_fits;

/// The size of `opj_tgt_node_t` where pointers have 64 bits, for the limit on allocations.
const SIZEOF_NODE: u64 = 24;

/// Marks the root, which has no parent.
const NO_PARENT: u32 = u32::MAX;

/// `opj_tgt_node_t`.
#[derive(Debug, Clone, Copy)]
struct Node {
    parent: u32,
    value: i32,
    low: i32,
}

/// `opj_tgt_tree_t`.
#[derive(Debug, Clone)]
pub(crate) struct TagTree {
    nodes: Vec<Node>,
}

impl TagTree {
    /// `opj_tgt_create`: none for a tree without nodes, or one that is too large.
    pub(crate) fn new(numleafsh: u32, numleafsv: u32) -> Option<TagTree> {
        let mut levels: Vec<(i32, i32)> = Vec::new();
        let (mut h, mut v) = (numleafsh as i32, numleafsv as i32);
        let mut numnodes = 0u32;
        loop {
            levels.push((h, v));
            // The product and the sum wrap, as in the C code.
            let n = h.wrapping_mul(v) as u32;
            numnodes = numnodes.wrapping_add(n);
            h = h.wrapping_add(1) / 2;
            v = v.wrapping_add(1) / 2;
            // The arrays of the C code hold 32 levels, more than 31-bit sizes can need.
            if n <= 1 || levels.len() == 31 {
                break;
            }
        }
        if numnodes == 0 || !allocation_fits(u64::from(numnodes) * SIZEOF_NODE) {
            return None;
        }
        let mut nodes = vec![
            Node {
                parent: NO_PARENT,
                value: 999,
                low: 0
            };
            numnodes as usize
        ];
        let mut node = 0usize;
        let mut parent = numleafsh.wrapping_mul(numleafsv);
        let mut parent0 = parent;
        for &(h, v) in &levels[..levels.len() - 1] {
            for j in 0..v {
                for pair in 0..h.wrapping_add(1) / 2 {
                    let children = if 2 * pair + 1 < h { 2 } else { 1 };
                    for child in nodes.iter_mut().skip(node).take(children) {
                        child.parent = parent;
                    }
                    node += children;
                    parent = parent.wrapping_add(1);
                }
                if (j & 1) != 0 || j == v - 1 {
                    parent0 = parent;
                } else {
                    parent = parent0;
                    parent0 = parent0.wrapping_add(h as u32);
                }
            }
        }
        if let Some(root) = nodes.get_mut(node) {
            root.parent = NO_PARENT;
        }
        Some(TagTree { nodes })
    }

    /// `opj_tgt_reset`.
    pub(crate) fn reset(&mut self) {
        for node in &mut self.nodes {
            node.value = 999;
            node.low = 0;
        }
    }

    /// `opj_tgt_decode`: whether the value of the leaf is below the threshold.
    pub(crate) fn decode(&mut self, bio: &mut Bio<'_>, leafno: u32, threshold: i32) -> bool {
        let mut path = [0u32; 32];
        let mut depth = 0;
        let mut at = leafno;
        while let Some(node) = self.nodes.get(at as usize) {
            if depth == path.len() {
                return false;
            }
            path[depth] = at;
            depth += 1;
            at = node.parent;
        }
        let mut low = 0;
        let mut below = false;
        for &at in path[..depth].iter().rev() {
            let node = &mut self.nodes[at as usize];
            if low > node.low {
                node.low = low;
            } else {
                low = node.low;
            }
            while low < threshold && low < node.value {
                if bio.read(1) != 0 {
                    node.value = low;
                } else {
                    low += 1;
                }
            }
            node.low = low;
            below = node.value < threshold;
        }
        below
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_the_parents_of_the_c_library() {
        let tree = TagTree::new(3, 2).unwrap();
        let parents: Vec<u32> = tree.nodes.iter().map(|n| n.parent).collect();
        assert_eq!(parents, [6, 6, 7, 6, 6, 7, 8, 8, NO_PARENT]);
        assert!(TagTree::new(0, 4).is_none());
        assert!(TagTree::new(1 << 15, 1 << 15).is_none());
    }

    #[test]
    fn decodes_a_value() {
        // One leaf of value 2: two zero bits, then a one.
        let mut tree = TagTree::new(1, 1).unwrap();
        let mut bio = Bio::new(&[0b0010_0000]);
        assert!(!tree.decode(&mut bio, 0, 1));
        assert!(!tree.decode(&mut bio, 0, 2));
        assert!(tree.decode(&mut bio, 0, 3));
    }
}
