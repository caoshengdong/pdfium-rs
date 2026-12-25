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
// Ported from PDFium: third_party/libopenjpeg/src/opj_intmath.h

//! Integer arithmetic, and the limit on the size of one allocation.

/// `opj_uint_adds`: the saturated sum.
pub(crate) fn uint_adds(a: u32, b: u32) -> u32 {
    a.saturating_add(b)
}

/// `opj_uint_subs`: the saturated difference.
pub(crate) fn uint_subs(a: u32, b: u32) -> u32 {
    a.saturating_sub(b)
}

/// `opj_int_ceildiv`. `b` must not be zero.
pub(crate) fn int_ceildiv(a: i32, b: i32) -> i32 {
    // The C code truncates the 64-bit quotient.
    ((i64::from(a) + i64::from(b) - 1) / i64::from(b)) as i32
}

/// `opj_uint_ceildiv`. `b` must not be zero.
pub(crate) fn uint_ceildiv(a: u32, b: u32) -> u32 {
    // The C code truncates the 64-bit quotient.
    ((u64::from(a) + u64::from(b) - 1) / u64::from(b)) as u32
}

/// `opj_uint64_ceildiv_res_uint32`. `b` must not be zero.
pub(crate) fn uint64_ceildiv_res_uint32(a: u64, b: u64) -> u32 {
    // The sum wraps and the quotient is truncated, as in the C code.
    (a.wrapping_add(b).wrapping_sub(1) / b) as u32
}

/// `opj_int_ceildivpow2`. `b` is at most 62.
pub(crate) fn int_ceildivpow2(a: i32, b: i32) -> i32 {
    int64_ceildivpow2(i64::from(a), b)
}

/// `opj_int64_ceildivpow2`. `b` is at most 62.
pub(crate) fn int64_ceildivpow2(a: i64, b: i32) -> i32 {
    // The C code truncates the 64-bit result.
    (a.wrapping_add(1i64.wrapping_shl(b as u32)).wrapping_sub(1)).wrapping_shr(b as u32) as i32
}

/// `opj_uint_ceildivpow2`. `b` is at most 63.
pub(crate) fn uint_ceildivpow2(a: u32, b: u32) -> u32 {
    // The C code truncates the 64-bit result.
    (u64::from(a)
        .wrapping_add(1u64.wrapping_shl(b))
        .wrapping_sub(1))
    .wrapping_shr(b) as u32
}

/// `opj_int_floordivpow2`.
pub(crate) fn int_floordivpow2(a: i32, b: i32) -> i32 {
    a.wrapping_shr(b as u32)
}

/// `opj_uint_floorlog2`.
pub(crate) fn uint_floorlog2(a: u32) -> u32 {
    a.checked_ilog2().unwrap_or(0)
}

/// PDFium's allocator refuses blocks of this many bytes and more
/// (`pdfium::internal::kMallocSizeLimit` behind `opj_malloc`).
const ALLOCATION_LIMIT: u64 = i32::MAX as u64 - (1 << 12);

/// Whether PDFium's `opj_malloc`, `opj_calloc`, `opj_realloc` and
/// `opj_image_data_alloc` accept a block of this many bytes.
pub(crate) fn allocation_fits(bytes: u64) -> bool {
    bytes < ALLOCATION_LIMIT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn divisions_round_up() {
        assert_eq!(uint_ceildiv(0, 7), 0);
        assert_eq!(uint_ceildiv(u32::MAX, 1), u32::MAX);
        assert_eq!(int_ceildiv(-7, 2), -3);
        assert_eq!(int_ceildivpow2(-7, 1), -3);
        assert_eq!(uint_ceildivpow2(u32::MAX, 32), 1);
        assert_eq!(uint_floorlog2(0), 0);
        assert_eq!(uint_floorlog2(1023), 9);
    }
}
