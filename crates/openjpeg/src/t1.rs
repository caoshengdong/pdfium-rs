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
// Copyright (c) 2007, Callum Lerwick <seg@haxxed.com>
// Copyright (c) 2012, Carl Hetherington
// Copyright (c) 2017, IntoPIX SA <support@intopix.com>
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
// Ported from PDFium: third_party/libopenjpeg/src/t1.c
// Ported from PDFium: third_party/libopenjpeg/src/t1.h

//! Tier-1: decodes the coefficients of the code-blocks.

use crate::ht_dec;
use crate::j2k::{ComponentCodingParameters, cblksty};
use crate::mqc::Mqc;
use crate::t1_luts::{LUT_CTXNO_SC, LUT_CTXNO_ZC, LUT_SPB};
use crate::tcd::{CodeBlock, TileComponent, empty_code_block_fails};

/// `T1_CTXNO_ZC`: the first zero coding context.
pub(crate) const CTXNO_ZC: usize = 0;
/// `T1_CTXNO_MAG`: the first context of the refinement pass.
const CTXNO_MAG: usize = 14;
/// `T1_CTXNO_AGG`: the run-length context.
pub(crate) const CTXNO_AGG: usize = 17;
/// `T1_CTXNO_UNI`: the uniform context.
pub(crate) const CTXNO_UNI: usize = 18;

// `opj_flag_t`: the state of four coefficients that are above each other, and of the
// coefficients around them. SIGMA is the significance of 3 columns by 6 rows (bits 0 to 17,
// row by row), CHI the sign of the 6 rows in the middle column, MU tells that a coefficient
// was refined, and PI that it was coded in the significance pass of the current bit plane.
const SIGMA_0: u32 = 1 << 0;
const SIGMA_1: u32 = 1 << 1;
const SIGMA_2: u32 = 1 << 2;
const SIGMA_3: u32 = 1 << 3;
const SIGMA_4: u32 = 1 << 4;
const SIGMA_5: u32 = 1 << 5;
const SIGMA_6: u32 = 1 << 6;
const SIGMA_7: u32 = 1 << 7;
const SIGMA_8: u32 = 1 << 8;
const SIGMA_15: u32 = 1 << 15;
const SIGMA_16: u32 = 1 << 16;
const SIGMA_17: u32 = 1 << 17;
const CHI_1_BIT: u32 = 19;
const MU_THIS: u32 = 1 << 20;
const PI_THIS: u32 = 1 << 21;
const PI_ALL: u32 = PI_THIS | PI_THIS << 3 | PI_THIS << 6 | PI_THIS << 9;
const CHI_5_BIT: u32 = 31;

/// `T1_SIGMA_THIS`.
const SIGMA_THIS: u32 = SIGMA_4;
/// `T1_SIGMA_NEIGHBOURS`.
const SIGMA_NEIGHBOURS: u32 =
    SIGMA_0 | SIGMA_1 | SIGMA_2 | SIGMA_3 | SIGMA_5 | SIGMA_6 | SIGMA_7 | SIGMA_8;

/// `opj_t1_t`: the buffers for decoding a code-block.
#[derive(Debug, Default)]
pub(crate) struct T1 {
    /// The coefficients of the code-block, row by row.
    pub(crate) data: Vec<i32>,
    /// A word for each four rows of a column, with a border of one word.
    flags: Vec<u32>,
    pub(crate) w: usize,
    pub(crate) h: usize,
}

/// `opj_t1_getctxtno_sc_or_spb_index`.
#[inline(always)]
fn sc_or_spb_index(flags: u32, prev: u32, next: u32, ci: u32) -> usize {
    let mut lu = (flags >> (ci * 3)) & (SIGMA_1 | SIGMA_3 | SIGMA_5 | SIGMA_7);
    lu |= (prev >> (CHI_1_BIT + ci * 3)) & 1;
    lu |= (next >> (CHI_1_BIT - 2 + ci * 3)) & (1 << 2);
    if ci == 0 {
        lu |= (flags >> (18 - 4)) & (1 << 4);
    } else {
        lu |= (flags >> (CHI_1_BIT - 4 + (ci - 1) * 3)) & (1 << 4);
    }
    lu |= (flags >> (22 - 6 + ci * 3)) & (1 << 6);
    lu as usize
}

/// `opj_t1_getctxno_mag`.
#[inline(always)]
fn ctxno_mag(flags: u32) -> usize {
    if flags & MU_THIS != 0 {
        CTXNO_MAG + 2
    } else if flags & SIGMA_NEIGHBOURS != 0 {
        CTXNO_MAG + 1
    } else {
        CTXNO_MAG
    }
}

/// The planes a pass works on: the coefficients, the flags and their widths.
struct Planes<'t> {
    data: &'t mut [i32],
    flags: &'t mut [u32],
    w: usize,
    h: usize,
    stride: usize,
}

impl Planes<'_> {
    /// `opj_t1_update_flags_macro`: the coefficient `ci` of the word at `at` becomes
    /// significant with the sign `s`. The change of the word itself is left to the caller.
    #[inline(always)]
    fn update_flags(&mut self, flags: &mut u32, at: usize, ci: u32, s: u32, vsc: bool) {
        // east
        self.flags[at - 1] |= SIGMA_5 << (3 * ci);
        // mark target as significant
        *flags |= ((s << CHI_1_BIT) | SIGMA_4) << (3 * ci);
        // west
        self.flags[at + 1] |= SIGMA_3 << (3 * ci);
        // north-west, north, north-east
        if ci == 0 && !vsc {
            let north = at - self.stride;
            self.flags[north] |= (s << CHI_5_BIT) | SIGMA_16;
            self.flags[north - 1] |= SIGMA_17;
            self.flags[north + 1] |= SIGMA_15;
        }
        // south-west, south, south-east
        if ci == 3 {
            let south = at + self.stride;
            self.flags[south] |= (s << 18) | SIGMA_1;
            self.flags[south - 1] |= SIGMA_2;
            self.flags[south + 1] |= SIGMA_0;
        }
    }

    /// Decodes the sign of a coefficient that becomes significant, and stores its value.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn set_significant(
        &mut self,
        mqc: &mut Mqc<'_>,
        flags: &mut u32,
        at: usize,
        data_at: usize,
        ci: u32,
        oneplushalf: i32,
        vsc: bool,
    ) {
        let lu = sc_or_spb_index(*flags, self.flags[at - 1], self.flags[at + 1], ci);
        let v = mqc.decode(usize::from(LUT_CTXNO_SC[lu])) ^ u32::from(LUT_SPB[lu]);
        self.data[data_at] = if v != 0 { -oneplushalf } else { oneplushalf };
        self.update_flags(flags, at, ci, v, vsc);
    }

    /// `opj_t1_dec_sigpass_raw`.
    fn sigpass_raw(&mut self, mqc: &mut Mqc<'_>, bpno: i32, vsc: bool) {
        let one = 1 << bpno;
        let oneplushalf = one | (one >> 1);
        for k in (0..self.h).step_by(4) {
            let rows = (self.h - k).min(4);
            for i in 0..self.w {
                let at = (k / 4 + 1) * self.stride + 1 + i;
                let mut flags = self.flags[at];
                if flags == 0 {
                    continue;
                }
                for j in 0..rows {
                    let ci = j as u32;
                    if flags & ((SIGMA_THIS | PI_THIS) << (ci * 3)) == 0
                        && flags & (SIGMA_NEIGHBOURS << (ci * 3)) != 0
                    {
                        if mqc.raw_decode() != 0 {
                            let v = mqc.raw_decode();
                            self.data[(k + j) * self.w + i] =
                                if v != 0 { -oneplushalf } else { oneplushalf };
                            self.update_flags(&mut flags, at, ci, v, vsc);
                        }
                        flags |= PI_THIS << (ci * 3);
                    }
                }
                self.flags[at] = flags;
            }
        }
    }

    /// `opj_t1_dec_sigpass_mqc`.
    fn sigpass_mqc(&mut self, mqc: &mut Mqc<'_>, bpno: i32, vsc: bool, zc: &[u8; 512]) {
        let one = 1 << bpno;
        let oneplushalf = one | (one >> 1);
        // A copy, so that the compiler can keep the registers of the decoder in registers.
        let mut coder = *mqc;
        for k in (0..self.h).step_by(4) {
            let rows = (self.h - k).min(4) as u32;
            for i in 0..self.w {
                let at = (k / 4 + 1) * self.stride + 1 + i;
                let mut flags = self.flags[at];
                if flags == 0 {
                    continue;
                }
                for ci in 0..rows {
                    if flags & ((SIGMA_THIS | PI_THIS) << (ci * 3)) == 0
                        && flags & (SIGMA_NEIGHBOURS << (ci * 3)) != 0
                    {
                        let ctxno = zc[((flags >> (ci * 3)) & SIGMA_NEIGHBOURS) as usize];
                        if coder.decode(usize::from(ctxno)) != 0 {
                            let data_at = (k + ci as usize) * self.w + i;
                            self.set_significant(
                                &mut coder,
                                &mut flags,
                                at,
                                data_at,
                                ci,
                                oneplushalf,
                                vsc,
                            );
                        }
                        flags |= PI_THIS << (ci * 3);
                    }
                }
                self.flags[at] = flags;
            }
        }
        *mqc = coder;
    }

    /// `opj_t1_dec_refpass_raw` and `opj_t1_dec_refpass_mqc`.
    #[inline(always)]
    fn refpass<const RAW: bool>(&mut self, mqc: &mut Mqc<'_>, bpno: i32) {
        let poshalf = (1 << bpno) >> 1;
        let mut coder = *mqc;
        for k in (0..self.h).step_by(4) {
            let rows = (self.h - k).min(4) as u32;
            for i in 0..self.w {
                let at = (k / 4 + 1) * self.stride + 1 + i;
                let mut flags = self.flags[at];
                if flags == 0 {
                    continue;
                }
                for ci in 0..rows {
                    if flags & ((SIGMA_THIS | PI_THIS) << (ci * 3)) == SIGMA_THIS << (ci * 3) {
                        let v = if RAW {
                            coder.raw_decode()
                        } else {
                            coder.decode(ctxno_mag(flags >> (ci * 3)))
                        };
                        let value = &mut self.data[(k + ci as usize) * self.w + i];
                        let up = (v != 0) != (*value < 0);
                        // The magnitude stays below 2^31: the bit plane is at most 30.
                        *value = value.wrapping_add(if up { poshalf } else { -poshalf });
                        flags |= MU_THIS << (ci * 3);
                    }
                }
                self.flags[at] = flags;
            }
        }
        *mqc = coder;
    }

    /// `opj_t1_dec_clnpass`.
    fn clnpass(&mut self, mqc: &mut Mqc<'_>, bpno: i32, vsc: bool, zc: &[u8; 512]) {
        let one = 1 << bpno;
        let oneplushalf = one | (one >> 1);
        let mut coder = *mqc;
        for k in (0..self.h).step_by(4) {
            let rows = (self.h - k).min(4) as u32;
            for i in 0..self.w {
                let at = (k / 4 + 1) * self.stride + 1 + i;
                let mut flags = self.flags[at];
                let mut first = 0;
                // Set when the run-length told that the coefficient `first` is significant.
                let mut partial = false;
                if flags == 0 && rows == 4 {
                    if coder.decode(CTXNO_AGG) == 0 {
                        continue;
                    }
                    first = coder.decode(CTXNO_UNI) << 1;
                    first |= coder.decode(CTXNO_UNI);
                    partial = true;
                }
                for ci in first..rows {
                    // After a run-length no coefficient was coded in this bit plane, so the
                    // test that the C code leaves out there is always true.
                    if flags & ((SIGMA_THIS | PI_THIS) << (ci * 3)) != 0 {
                        continue;
                    }
                    if !partial {
                        let ctxno = zc[((flags >> (ci * 3)) & SIGMA_NEIGHBOURS) as usize];
                        if coder.decode(usize::from(ctxno)) == 0 {
                            continue;
                        }
                    }
                    partial = false;
                    let data_at = (k + ci as usize) * self.w + i;
                    self.set_significant(&mut coder, &mut flags, at, data_at, ci, oneplushalf, vsc);
                }
                self.flags[at] = flags & !PI_ALL;
            }
        }
        *mqc = coder;
    }
}

impl T1 {
    /// `opj_t1_allocate_buffers`: clears the buffers for a code-block of this size, which is at
    /// most 1024 by 1024 and has at most 4096 coefficients.
    pub(crate) fn allocate_buffers(&mut self, w: usize, h: usize) {
        self.data.clear();
        self.data.resize(w * h, 0);
        let stride = w + 2;
        let rows = h.div_ceil(4);
        self.flags.clear();
        self.flags.resize((rows + 2) * stride, 0);
        // The border words stop any passes being interested in them.
        self.flags[..stride].fill(PI_ALL);
        self.flags[(rows + 1) * stride..].fill(PI_ALL);
        if !h.is_multiple_of(4) {
            let missing = PI_ALL & !((PI_THIS << (3 * (h % 4))) - PI_THIS);
            self.flags[rows * stride..(rows + 1) * stride].fill(missing & PI_ALL);
        }
        self.w = w;
        self.h = h;
    }

    /// `opj_t1_decode_cblk`: decodes the passes of a code-block. False for a number of bit
    /// planes that does not fit.
    fn decode_cblk(
        &mut self,
        cblk: &CodeBlock,
        cblkdata: &[u8],
        orient: u32,
        roishift: u32,
        style: u32,
    ) -> bool {
        self.allocate_buffers(cblk.width() as usize, cblk.height() as usize);
        // A sum past 2^32 wraps to the same signed number as in the C code.
        let mut bpno_plus_one = roishift.wrapping_add(cblk.numbps) as i32;
        if bpno_plus_one >= 31 {
            return false;
        }
        if cblk.corrupted || cblk.chunks.is_empty() {
            return true;
        }
        let zc: &[u8; 512] = match LUT_CTXNO_ZC.as_chunks().0.get(orient as usize) {
            Some(table) => table,
            None => return false,
        };
        let vsc = style & cblksty::VSC != 0;
        let stride = self.w + 2;
        let mut planes = Planes {
            data: &mut self.data,
            flags: &mut self.flags,
            w: self.w,
            h: self.h,
            stride,
        };
        let mut mqc = Mqc::new();
        mqc.reset_states();
        let mut passtype = 2;
        let mut index = 0usize;
        for seg in &cblk.segs[..(cblk.real_num_segs as usize).min(cblk.segs.len())] {
            // BYPASS mode
            let raw = bpno_plus_one <= cblk.numbps as i32 - 4
                && passtype < 2
                && style & cblksty::LAZY != 0;
            let end = index.saturating_add(seg.len as usize).min(cblkdata.len());
            let segment = &cblkdata[index.min(end)..end];
            index = end;
            if raw {
                mqc.raw_init_dec(segment);
            } else {
                mqc.init_dec(segment);
            }
            for _ in 0..seg.real_num_passes {
                if bpno_plus_one < 1 {
                    break;
                }
                match (passtype, raw) {
                    (0, true) => planes.sigpass_raw(&mut mqc, bpno_plus_one, vsc),
                    (0, false) => planes.sigpass_mqc(&mut mqc, bpno_plus_one, vsc, zc),
                    (1, true) => planes.refpass::<true>(&mut mqc, bpno_plus_one),
                    (1, false) => planes.refpass::<false>(&mut mqc, bpno_plus_one),
                    _ => {
                        planes.clnpass(&mut mqc, bpno_plus_one, vsc, zc);
                        // opj_t1_dec_clnpass_check_segsym: the symbol is not looked at.
                        if style & cblksty::SEGSYM != 0 {
                            for _ in 0..4 {
                                mqc.decode(CTXNO_UNI);
                            }
                        }
                    }
                }
                if style & cblksty::RESET != 0 && !raw {
                    mqc.reset_states();
                }
                passtype += 1;
                if passtype == 3 {
                    passtype = 0;
                    bpno_plus_one -= 1;
                }
            }
        }
        true
    }

    /// The region of interest part of `opj_t1_clbl_decode_processor`: scales the coefficients
    /// that are above the background down.
    fn unshift_roi(&mut self, roishift: i32) {
        if roishift >= 31 {
            self.data.fill(0);
        } else if roishift > 0 {
            let thresh = 1 << roishift;
            for value in &mut self.data {
                let mag = value.wrapping_abs();
                if mag >= thresh {
                    let mag = mag >> roishift;
                    *value = if *value < 0 { -mag } else { mag };
                }
            }
        }
    }
}

/// `opj_t1_decode_cblks`: decodes the code-blocks of a tile component into the data of the
/// component or, when only a part of the tile is wanted, into buffers of the code-blocks. The
/// code-blocks for which there is no data stay zero.
pub(crate) fn decode_cblks(
    tile_data: &[u8],
    tilec: &mut TileComponent,
    tccp: &ComponentCodingParameters,
    whole_tile_decoding: bool,
) -> bool {
    let mut t1 = T1::default();
    let mut joined: Vec<u8> = Vec::new();
    let minimum = tilec.minimum_num_resolutions as usize;
    let Some(last) = minimum
        .checked_sub(1)
        .and_then(|last| tilec.resolutions.get(last))
    else {
        return true;
    };
    let tile_w = last.width() as usize;
    let mut previous = (0, 0);
    for res in tilec.resolutions.iter_mut().take(minimum) {
        for band in &mut res.bands {
            if empty_code_block_fails(tccp.roishift, tccp.cblksty)
                && !band.is_empty()
                && band.is_of_interest([band.x0, band.y0, band.x1, band.y1])
            {
                return false;
            }
            let mut precincts = std::mem::take(&mut band.precincts);
            for precinct in precincts.values_mut() {
                let area = [precinct.x0, precinct.y0, precinct.x1, precinct.y1];
                if !band.is_of_interest(area) {
                    precinct
                        .cblks
                        .iter_mut()
                        .flatten()
                        .for_each(|cblk| cblk.decoded_data = None);
                    continue;
                }
                for cblk in precinct.cblks.iter_mut().flatten() {
                    let area = [cblk.x0, cblk.y0, cblk.x1, cblk.y1];
                    if !band.is_of_interest(area) {
                        cblk.decoded_data = None;
                        continue;
                    }
                    if !whole_tile_decoding
                        && (cblk.decoded_data.is_some() || cblk.width() == 0 || cblk.height() == 0)
                    {
                        continue;
                    }
                    // A single chunk stays where it is. Its position matters to the High
                    // Throughput decoder, which reads aligned words in the C code.
                    let (cblkdata, position) = match cblk.chunks.as_slice() {
                        [chunk] => (chunk.slice(tile_data), chunk.offset),
                        chunks => {
                            joined.clear();
                            for chunk in chunks {
                                joined.extend_from_slice(chunk.slice(tile_data));
                            }
                            (joined.as_slice(), 0)
                        }
                    };
                    let decoded = if tccp.cblksty & cblksty::HT != 0 {
                        ht_dec::decode_cblk(
                            &mut t1,
                            cblk,
                            cblkdata,
                            position,
                            tccp.roishift as u32,
                            tccp.cblksty,
                        )
                    } else {
                        t1.decode_cblk(
                            cblk,
                            cblkdata,
                            band.bandno,
                            tccp.roishift as u32,
                            tccp.cblksty,
                        )
                    };
                    if !decoded {
                        return false;
                    }
                    t1.unshift_roi(tccp.roishift);
                    let stepsize = 0.5 * band.stepsize;
                    let convert = |value: i32| {
                        if tccp.qmfbid == 1 {
                            value / 2
                        } else {
                            (value as f32 * stepsize).to_bits() as i32
                        }
                    };
                    if !whole_tile_decoding {
                        // The C code gets only zeros here from High Throughput code-blocks:
                        // their decoder writes to the buffer for whole tiles. That is not
                        // repeated, as PDFium never decodes a part of an image.
                        cblk.decoded_data = Some(t1.data.iter().map(|&v| convert(v)).collect());
                        continue;
                    }
                    if t1.data.is_empty() {
                        continue;
                    }
                    let (mut x, mut y) = (cblk.x0 - band.x0, cblk.y0 - band.y0);
                    if band.bandno & 1 != 0 {
                        x += previous.0;
                    }
                    if band.bandno & 2 != 0 {
                        y += previous.1;
                    }
                    let Some(data) = tilec.data.as_deref_mut() else {
                        return false;
                    };
                    let start = y as usize * tile_w + x as usize;
                    let rows = t1.data.chunks_exact(t1.w);
                    for (row, values) in rows.enumerate() {
                        let at = start + row * tile_w;
                        for (to, &value) in data[at..at + t1.w].iter_mut().zip(values) {
                            *to = convert(value);
                        }
                    }
                }
            }
            band.precincts = precincts;
        }
        previous = (res.x1 - res.x0, res.y1 - res.y0);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_the_missing_rows() {
        let mut t1 = T1::default();
        t1.allocate_buffers(3, 6);
        assert_eq!(t1.flags.len(), 4 * 5);
        assert!(t1.flags[..5].iter().all(|&f| f == PI_ALL));
        assert!(t1.flags[5..10].iter().all(|&f| f == 0));
        assert!(
            t1.flags[10..15]
                .iter()
                .all(|&f| f == (PI_THIS << 6 | PI_THIS << 9))
        );
        assert!(t1.flags[15..].iter().all(|&f| f == PI_ALL));
    }
}
