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
// Ported from PDFium: third_party/libopenjpeg/src/mct.c

//! The inverse multiple component transforms.
//!
//! Samples of the irreversible transform are the bits of an `f32` in an `i32`, like in the
//! tile buffers of the C code.

/// `opj_mct_decode`: the inverse reversible transform.
pub(crate) fn decode(c0: &mut [i32], c1: &mut [i32], c2: &mut [i32]) {
    for ((c0, c1), c2) in c0.iter_mut().zip(c1).zip(c2) {
        let (y, u, v) = (*c0, *c1, *c2);
        // Damaged data can overflow; the sums wrap.
        let g = y.wrapping_sub(u.wrapping_add(v) >> 2);
        *c0 = v.wrapping_add(g);
        *c1 = g;
        *c2 = u.wrapping_add(g);
    }
}

/// `opj_mct_decode_real`: the inverse irreversible transform.
pub(crate) fn decode_real(c0: &mut [i32], c1: &mut [i32], c2: &mut [i32]) {
    for ((c0, c1), c2) in c0.iter_mut().zip(c1).zip(c2) {
        let y = f32::from_bits(*c0 as u32);
        let u = f32::from_bits(*c1 as u32);
        let v = f32::from_bits(*c2 as u32);
        let r = y + (v * 1.402);
        let g = y - (u * 0.34413) - (v * 0.71414);
        let b = y + (u * 1.772);
        *c0 = r.to_bits() as i32;
        *c1 = g.to_bits() as i32;
        *c2 = b.to_bits() as i32;
    }
}

/// `opj_mct_decode_custom`: multiplies `n` samples of all components with a matrix that has a
/// row for each component.
pub(crate) fn decode_custom(matrix: &[f32], n: usize, data: &mut [&mut [i32]]) {
    if data.is_empty() {
        return;
    }
    let mut current = vec![0f32; data.len()];
    for i in 0..n {
        for (value, component) in current.iter_mut().zip(data.iter()) {
            *value = f32::from_bits(component[i] as u32);
        }
        for (row, component) in matrix.chunks_exact(current.len()).zip(data.iter_mut()) {
            let mut result = 0f32;
            for (factor, value) in row.iter().zip(&current) {
                result += factor * value;
            }
            component[i] = result.to_bits() as i32;
        }
    }
}
