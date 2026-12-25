//
// This software is released under the 2-Clause BSD license, included
// below.
//
// Copyright (c) 2021, Aous Naman
// Copyright (c) 2021, Kakadu Software Pty Ltd, Australia
// Copyright (c) 2021, The University of New South Wales, Australia
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are
// met:
//
// 1. Redistributions of source code must retain the above copyright
// notice, this list of conditions and the following disclaimer.
//
// 2. Redistributions in binary form must reproduce the above copyright
// notice, this list of conditions and the following disclaimer in the
// documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS
// IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED
// TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A
// PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
// HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
// SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED
// TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
// PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
// LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
// NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// This file is part of the OpenJpeg software implementation.
// File: ht_dec.c
// Author: Aous Naman
// Date: 01 September 2021
//
//
// Ported from PDFium: third_party/libopenjpeg/src/ht_dec.c

//! Decodes the code-blocks of High Throughput JPEG 2000 (ITU-T T.814 | ISO/IEC 15444-15).

use crate::j2k::cblksty;
use crate::t1::T1;
use crate::t1_ht_luts::{VLC_TBL0, VLC_TBL1};
use crate::tcd::CodeBlock;

/// `mel_exp`: the MEL exponents.
static MEL_EXP: [u32; 13] = [0, 0, 0, 1, 1, 1, 2, 2, 2, 3, 3, 4, 5];

/// The length of the significance arrays: a word for 8 of the 1024 columns, one more for what
/// goes outside, rounded up as in the C code.
const SIGMA_LEN: usize = 132;

/// `dec_mel_t`: reads the runs of the MEL segment.
struct Mel<'a> {
    data: &'a [u8],
    pos: usize,
    /// The bits that were read, the next one at the top.
    tmp: u64,
    bits: u32,
    /// The number of bytes left in the segment.
    size: i32,
    /// The next byte has a stuffed bit.
    unstuff: bool,
    /// The state of the decoder.
    k: usize,
    /// The number of runs in `runs`.
    num_runs: u32,
    /// Decoded runs, 7 bits for each.
    runs: u64,
}

impl<'a> Mel<'a> {
    /// `mel_init`. `position` is the address of `data` modulo 4 in the C code, which reads
    /// single bytes up to an aligned address.
    fn new(data: &'a [u8], position: usize, lcup: usize, scup: usize) -> Option<Mel<'a>> {
        let mut mel = Mel {
            data,
            pos: lcup - scup,
            tmp: 0,
            bits: 0,
            size: scup as i32 - 1,
            unstuff: false,
            k: 0,
            num_runs: 0,
            runs: 0,
        };
        let num = 4 - (position.wrapping_add(mel.pos) & 3);
        for _ in 0..num {
            let next = mel.data.get(mel.pos).copied().unwrap_or(0xff);
            if mel.unstuff && next > 0x8f {
                return None;
            }
            let mut d = if mel.size > 0 { next } else { 0xff };
            if mel.size == 1 {
                // The MEL and the VLC segments can overlap in the last byte.
                d |= 0xf;
            }
            if mel.size > 0 {
                mel.pos += 1;
            }
            mel.size -= 1;
            let d_bits = 8 - u32::from(mel.unstuff);
            mel.tmp = (mel.tmp << d_bits) | u64::from(d);
            mel.bits += d_bits;
            mel.unstuff = d == 0xff;
        }
        mel.tmp <<= 64 - mel.bits;
        Some(mel)
    }

    /// `mel_read`: four more bytes, 0xFF behind the end.
    fn read(&mut self) {
        if self.bits > 32 {
            return;
        }
        let mut t = 0u32;
        let mut bits = 0;
        for _ in 0..4 {
            let mut byte = 0xff;
            if self.size > 0 {
                byte = self.data.get(self.pos).copied().unwrap_or(0xff);
                if self.size == 1 {
                    byte |= 0xf;
                }
                self.pos += 1;
                self.size -= 1;
            }
            let byte_bits = 8 - u32::from(self.unstuff);
            t = (t << byte_bits) | u32::from(byte);
            bits += byte_bits;
            self.unstuff = byte == 0xff;
        }
        self.tmp |= u64::from(t) << (64 - bits - self.bits);
        self.bits += bits;
    }

    /// `mel_decode`: decodes up to 8 runs.
    fn decode(&mut self) {
        if self.bits < 6 {
            self.read();
        }
        while self.bits >= 6 && self.num_runs < 8 {
            let eval = MEL_EXP[self.k];
            let run;
            if self.tmp >> 63 != 0 {
                // A stretch of zeros that does not end in a one.
                run = ((1u64 << eval) - 1) << 1;
                self.k = (self.k + 1).min(12);
                self.tmp <<= 1;
                self.bits -= 1;
            } else {
                // A stretch of zeros that ends in a one.
                run = (((self.tmp >> (63 - eval)) & ((1 << eval) - 1)) << 1) + 1;
                self.k = self.k.saturating_sub(1);
                self.tmp <<= eval + 1;
                self.bits -= eval + 1;
            }
            let at = self.num_runs * 7;
            self.runs &= !(0x3f << at);
            self.runs |= run << at;
            self.num_runs += 1;
        }
    }

    /// `mel_get_run`.
    fn get_run(&mut self) -> i32 {
        if self.num_runs == 0 {
            self.decode();
        }
        let run = (self.runs & 0x7f) as i32;
        self.runs >>= 7;
        self.num_runs = self.num_runs.saturating_sub(1);
        run
    }
}

/// `rev_struct_t`: reads a segment from its end to its start.
#[derive(Default)]
struct Reverse<'a> {
    data: &'a [u8],
    /// The byte to read next. It can be one before the start.
    pos: isize,
    /// The bits that were read, the next one at the bottom.
    tmp: u64,
    bits: u32,
    /// The number of bytes left.
    size: i32,
    /// The last byte was above 0x8F: the next one is unstuffed if it is 0x7F.
    unstuff: bool,
}

impl<'a> Reverse<'a> {
    /// `rev_init`: the VLC segment.
    fn new_vlc(data: &'a [u8], position: usize, lcup: usize, scup: usize) -> Reverse<'a> {
        let mut vlc = Reverse {
            data,
            pos: lcup as isize - 2,
            size: scup as i32 - 2,
            ..Default::default()
        };
        // The first byte has only the upper four bits.
        let d = vlc.next_byte();
        vlc.tmp = u64::from(d >> 4);
        vlc.bits = 4 - u32::from((vlc.tmp & 7) == 7);
        vlc.unstuff = d > 0x8f;
        let num = 1 + vlc.alignment(position);
        for _ in 0..num.min(vlc.size) {
            let d = vlc.next_byte();
            vlc.push(d);
            vlc.size -= 1;
        }
        vlc.read();
        vlc
    }

    /// `rev_init_mrp`: the segment of the magnitude refinement pass.
    fn new_mrp(data: &'a [u8], position: usize, lcup: usize, len2: usize) -> Reverse<'a> {
        let mut mrp = Reverse {
            data,
            pos: (lcup + len2) as isize - 1,
            size: len2 as i32,
            unstuff: true,
            ..Default::default()
        };
        for _ in 0..1 + mrp.alignment(position) {
            let d = if mrp.size > 0 { mrp.next_byte() } else { 0 };
            mrp.size -= 1;
            mrp.push(d);
        }
        mrp.read();
        mrp
    }

    /// The address of the next byte modulo 4 in the C code.
    fn alignment(&self, position: usize) -> i32 {
        (position as isize).wrapping_add(self.pos).rem_euclid(4) as i32
    }

    fn next_byte(&mut self) -> u8 {
        let byte = usize::try_from(self.pos)
            .ok()
            .and_then(|pos| self.data.get(pos))
            .copied();
        self.pos -= 1;
        byte.unwrap_or(0)
    }

    fn push(&mut self, d: u8) {
        self.tmp |= u64::from(d) << self.bits;
        self.bits += 8 - u32::from(self.unstuff && (d & 0x7f) == 0x7f);
        self.unstuff = d > 0x8f;
    }

    /// `rev_read` and `rev_read_mrp`: four more bytes, zero before the start.
    fn read(&mut self) {
        if self.bits > 32 {
            return;
        }
        for _ in 0..4 {
            let mut d = 0;
            if self.size > 0 {
                d = self.next_byte();
                self.size -= 1;
            }
            self.push(d);
        }
    }

    /// `rev_fetch` and `rev_fetch_mrp`: the next 32 bits, without consuming them.
    #[inline]
    fn fetch(&mut self) -> u32 {
        if self.bits < 32 {
            self.read();
            if self.bits < 32 {
                self.read();
            }
        }
        self.tmp as u32
    }

    /// `rev_advance` and `rev_advance_mrp`: consumes bits and returns what follows. There are
    /// at least as many bits as the callers consume after a fetch.
    #[inline]
    fn advance(&mut self, num_bits: u32) -> u32 {
        self.tmp >>= num_bits;
        self.bits = self.bits.saturating_sub(num_bits);
        self.tmp as u32
    }
}

/// `frwd_struct_t`: reads a segment from its start.
#[derive(Default)]
struct Forward<'a> {
    data: &'a [u8],
    pos: usize,
    /// The bits that were read, the next one at the bottom.
    tmp: u64,
    bits: u32,
    /// The next byte has a stuffed bit.
    unstuff: bool,
    /// `X`: the byte that follows the end.
    fill: u8,
}

impl<'a> Forward<'a> {
    /// `frwd_init`. `position` is the address of `data`, like in [`Mel::new`].
    fn new(data: &'a [u8], position: usize, fill: u8) -> Forward<'a> {
        let mut reader = Forward {
            data,
            fill,
            ..Default::default()
        };
        reader.read_bytes(4 - (position & 3));
        reader.read_bytes(4);
        reader
    }

    /// `frwd_read`.
    #[inline]
    fn read_bytes(&mut self, count: usize) {
        for _ in 0..count {
            let d = self.data.get(self.pos).copied().unwrap_or(self.fill);
            self.pos += 1;
            self.tmp |= u64::from(d) << self.bits;
            self.bits += 8 - u32::from(self.unstuff);
            self.unstuff = d == 0xff;
        }
    }

    /// `frwd_fetch`: the next 32 bits, without consuming them.
    #[inline]
    fn fetch(&mut self) -> u32 {
        if self.bits < 32 {
            self.read_bytes(4);
            if self.bits < 32 {
                self.read_bytes(4);
            }
        }
        self.tmp as u32
    }

    /// `frwd_advance`.
    #[inline]
    fn advance(&mut self, num_bits: u32) {
        self.tmp >>= num_bits;
        self.bits = self.bits.saturating_sub(num_bits);
    }
}

/// The table in `decode_init_uvlc` and `decode_noninit_uvlc`, by the next three bits: 2 bits of
/// prefix length, 3 bits of suffix length, 3 bits of prefix value (table 3 of ITU-T T.814).
static UVLC_DEC: [u8; 8] = [
    3 | (5 << 2) | (5 << 5),
    1 | (1 << 5),
    2 | (2 << 5),
    1 | (1 << 5),
    3 | (1 << 2) | (3 << 5),
    1 | (1 << 5),
    2 | (2 << 5),
    1 | (1 << 5),
];

/// Reads the U-VLC codes; counts the consumed bits.
struct Uvlc {
    vlc: u32,
    consumed: u32,
}

impl Uvlc {
    fn bits(&mut self, count: u32) -> u32 {
        let value = self.vlc & ((1 << count) - 1);
        self.vlc >>= count;
        self.consumed += count;
        value
    }

    fn prefix(&mut self) -> u32 {
        let d = u32::from(UVLC_DEC[(self.vlc & 7) as usize]);
        self.bits(d & 3);
        d
    }

    fn suffix(&mut self, d: u32) -> u32 {
        (d >> 5) + self.bits((d >> 2) & 7)
    }
}

/// `decode_init_uvlc` and `decode_noninit_uvlc`: the number of consumed bits, and u + kappa of
/// two quads. Kappa is 1 here for the lines after the first, too.
fn decode_uvlc(vlc: u32, mode: u32, initial: bool) -> (u32, [u32; 2]) {
    let mut code = Uvlc { vlc, consumed: 0 };
    let mut u = [1, 1];
    match mode {
        0 => {}
        1 | 2 => {
            let d = code.prefix();
            u[mode as usize - 1] = code.suffix(d) + 1;
        }
        _ => {
            let d1 = code.prefix();
            if initial && mode == 3 && (d1 & 3) > 2 {
                u[1] = code.bits(1) + 2;
                u[0] = code.suffix(d1) + 1;
            } else {
                let d2 = code.prefix();
                // Mode 4 is both offsets, and a MEL event of 1.
                let kappa = if mode == 4 { 3 } else { 1 };
                u[0] = code.suffix(d1) + kappa;
                u[1] = code.suffix(d2) + kappa;
            }
        }
    }
    (code.consumed, u)
}

/// The number of bits that a value needs.
fn bit_length(value: u32) -> u8 {
    (32 - value.leading_zeros()) as u8
}

/// The parts of `opj_t1_ht_decode_cblk` that work on a stripe of four rows after the cleanup
/// pass.
struct Refinement<'d> {
    data: &'d mut [u32],
    width: usize,
    /// The number of bit planes.
    p: u32,
    stripe_causal: bool,
    /// The significant coefficients: a nibble for each column, a bit for each row. The two
    /// arrays are for stripes with even and with odd numbers.
    sigma: [[u32; SIGMA_LEN]; 2],
    /// The coefficients that may become significant in the significance propagation pass.
    mbr: [[u32; SIGMA_LEN]; 2],
}

/// Spreads the significance in a row of nibbles to the columns next to it.
fn spread(prev: u32, sig: u32, next: u32) -> u32 {
    prev >> 28 | sig << 4 | sig >> 4 | next << 28
}

/// The pattern of the rows that exist in a stripe.
fn row_pattern(rows: usize) -> u32 {
    match rows {
        1 => 0x1111_1111,
        2 => 0x3333_3333,
        3 => 0x7777_7777,
        _ => 0xffff_ffff,
    }
}

impl Refinement<'_> {
    /// The magnitude refinement pass of the stripe that starts at row `y`.
    fn magnitude_refinement(&mut self, magref: &mut Reverse<'_>, y: usize, which: usize) {
        let half = 1 << (self.p - 2);
        for i in (0..self.width).step_by(8) {
            let mut cwd = magref.fetch();
            let sig = self.sigma[which][i / 8];
            let mut rest = sig;
            while rest != 0 {
                let bit = rest.trailing_zeros() as usize;
                rest &= rest - 1;
                let at = (y + bit % 4) * self.width + i + bit / 4;
                if let Some(value) = self.data.get_mut(at) {
                    *value ^= (1 - (cwd & 1)) << (self.p - 1);
                    *value |= half;
                }
                cwd >>= 1;
            }
            magref.advance(sig.count_ones());
        }
    }

    /// Generates `mbr` of a stripe: the neighbours of its significant coefficients.
    fn make_membership(&mut self, which: usize) {
        let sigma = &self.sigma[which];
        let mut prev = 0;
        for i in 0..self.width.div_ceil(8) {
            let sig = sigma[i];
            let t = sig | spread(prev, sig, sigma[i + 1]);
            prev = sig;
            let z = t | (t & 0x7777_7777) << 1 | (t & 0xeeee_eeee) >> 1;
            self.mbr[which][i] = z & !sig;
        }
    }

    /// Adds the neighbours of the significant coefficients in the next stripe to `mbr`.
    fn add_next_stripe(&mut self, which: usize) {
        let next = &self.sigma[which ^ 1];
        let mut prev = 0;
        for i in 0..self.width.div_ceil(8) {
            let sig = next[i];
            let t = sig | spread(prev, sig, next[i + 1]);
            prev = sig;
            if !self.stripe_causal {
                self.mbr[which][i] |= (t & 0x1111_1111) << 3;
            }
            self.mbr[which][i] &= !self.sigma[which][i];
        }
    }

    /// The significance propagation pass of the stripe that starts at row `y`.
    fn significance_propagation(
        &mut self,
        sigprop: &mut Forward<'_>,
        y: usize,
        which: usize,
        pattern: u32,
    ) {
        /// The neighbours in and after the column of a coefficient in each row.
        const PROPAGATE: [u32; 4] = [0x32, 0x74, 0xe8, 0xc0];
        let val = 3 << (self.p - 2);
        let next = which ^ 1;
        for i in (0..self.width).step_by(8) {
            let word = i / 8;
            let cur_sig = self.sigma[which][word];
            let mut mbr = self.mbr[which][word] & pattern;
            let mut new_sig = 0u32;
            if mbr != 0 {
                for n in [0, 4] {
                    let mut cwd = sigprop.fetch();
                    let mut cnt = 0;
                    let inv_sig = !cur_sig & pattern;
                    let end = (n + 4).min(self.width - i);
                    for j in n..end {
                        for (row, propagate) in PROPAGATE.iter().enumerate() {
                            let sample = 1 << (4 * j + row);
                            if mbr & sample != 0 {
                                if cwd & 1 != 0 {
                                    new_sig |= sample;
                                    mbr |= (propagate << (4 * j)) & inv_sig;
                                }
                                cwd >>= 1;
                                cnt += 1;
                            }
                        }
                    }
                    // The signs follow.
                    for j in n..end {
                        for row in 0..4 {
                            if new_sig & (1 << (4 * j + row)) != 0 {
                                let at = (y + row) * self.width + i + j;
                                if let Some(value) = self.data.get_mut(at) {
                                    *value |= (cwd & 1) << 31 | val;
                                }
                                cwd >>= 1;
                                cnt += 1;
                            }
                        }
                    }
                    sigprop.advance(cnt);
                    if n == 4 {
                        // The first column of the next word.
                        let mut t = new_sig >> 28;
                        t |= (t & 0xe) >> 1 | (t & 7) << 1;
                        self.mbr[which][word + 1] |= t & !self.sigma[which][word + 1];
                    }
                }
            }
            // The next stripe.
            new_sig |= cur_sig;
            let ux = (new_sig & 0x8888_8888) >> 3;
            let tx = ux | ux << 4 | ux >> 4;
            if word > 0 {
                self.mbr[next][word - 1] |= (ux << 28) & !self.sigma[next][word - 1];
            }
            self.mbr[next][word] |= tx & !self.sigma[next][word];
            self.mbr[next][word + 1] |= (ux >> 28) & !self.sigma[next][word + 1];
        }
    }
}

/// `opj_t1_ht_decode_cblk`: decodes the cleanup, the significance propagation and the magnitude
/// refinement pass of a code-block. `position` is the place of `coded` in the data of the tile:
/// the C code reads single bytes up to an aligned address, and looks for a wrong sequence only
/// there. False when the code-block is damaged.
pub(crate) fn decode_cblk(
    t1: &mut T1,
    cblk: &CodeBlock,
    coded: &[u8],
    position: usize,
    roishift: u32,
    style: u32,
) -> bool {
    // Regions of interest are not supported.
    if roishift != 0 {
        return false;
    }
    let (width, height) = (cblk.width() as usize, cblk.height() as usize);
    t1.allocate_buffers(width, height);
    if cblk.mb == 0 || cblk.chunks.is_empty() {
        return true;
    }
    // numbps = Mb + 1 - zero_bplanes. Both steps can wrap for wrong exponents in the file, which
    // the tests below find.
    let zero_bplanes = cblk.mb.wrapping_add(1).wrapping_sub(cblk.numbps);

    let segment = |index: usize| {
        cblk.segs
            .get(index)
            .filter(|_| index < cblk.numsegs as usize)
            .map(|s| (s.real_num_passes, s.len))
    };
    let (passes1, len1) = segment(0).unwrap_or((0, 0));
    let (passes2, len2) = segment(1).unwrap_or((0, 0));
    let mut num_passes = passes1.saturating_add(passes2);
    let lengths1 = if num_passes > 0 { len1 as usize } else { 0 };
    let lengths2 = if num_passes > 1 { len2 as usize } else { 0 };
    if num_passes > 1 && lengths2 == 0 {
        num_passes = 1;
    }
    if num_passes > 3 {
        return false;
    }
    // More bit planes do not fit 32 bits.
    if cblk.mb > 30 || zero_bplanes > cblk.mb {
        return false;
    }
    if zero_bplanes == cblk.mb && num_passes > 1 {
        num_passes = 1;
    }
    let p = cblk.numbps;
    let max_u = zero_bplanes + 1;
    if lengths1 < 2 || lengths1 + lengths2 > coded.len() {
        return false;
    }
    let lcup = lengths1;
    let scup = (usize::from(coded[lcup - 1]) << 4) + usize::from(coded[lcup - 2] & 0xf);
    if scup < 2 || scup > lcup || scup > 4079 {
        return false;
    }

    let Some(mut mel) = Mel::new(coded, position, lcup, scup) else {
        return false;
    };
    let mut vlc = Reverse::new_vlc(coded, position, lcup, scup);
    let mut magsgn = Forward::new(&coded[..lcup - scup], position, 0xff);
    let (mut sigprop, mut magref) = Default::default();
    if num_passes > 1 {
        let data = &coded[lengths1..lengths1 + lengths2];
        sigprop = Forward::new(data, position.wrapping_add(lengths1), 0);
    }
    if num_passes > 2 {
        magref = Reverse::new_mrp(coded, position, lengths1, lengths2);
    }

    let mut decoded = vec![0u32; width * height];
    let mut state = Refinement {
        data: &mut decoded,
        width,
        p,
        stripe_causal: style & cblksty::VSC != 0,
        sigma: [[0; SIGMA_LEN]; 2],
        mbr: [[0; SIGMA_LEN]; 2],
    };
    // One byte for each quad of the line above, and one more on both sides. The top bit is
    // set when a coefficient in the lower row of the quad or of the one before is
    // significant, the others are the largest exponent there.
    let mut line_state = [0u8; 528];
    let mut run = mel.get_run();

    let mut y = 0;
    while y < height {
        let initial = y == 0;
        let which = (y / 4) & 1;
        // The place of the rows in a nibble of sigma.
        let row_shift = (y & 2) as u32;
        let mut quad = 0;
        let mut ls0 = line_state[0];
        line_state[0] = 0;
        // The context for the next quad.
        let mut c_q = 0u32;
        for x in (0..width).step_by(4) {
            // A fetch is enough for the codes of two quads.
            let mut vlc_val = vlc.fetch();
            let mut qinf = [0u32; 2];
            for (q, info) in qinf.iter_mut().enumerate() {
                if q == 1 && x + 2 >= width {
                    break;
                }
                if !initial {
                    let above = if q == 0 { ls0 } else { line_state[quad + 1] };
                    c_q |= u32::from(above >> 7);
                    c_q |= u32::from(line_state[quad + q + 1] >> 5) & 4;
                }
                let table = if initial { &VLC_TBL0 } else { &VLC_TBL1 };
                *info = u32::from(table[(c_q << 7 | (vlc_val & 0x7f)) as usize]);
                if c_q == 0 {
                    // The zero context takes a MEL event, which are counted by two.
                    run -= 2;
                    if run != -1 {
                        *info = 0;
                    }
                    if run < 0 {
                        run = mel.get_run();
                    }
                }
                c_q = if initial {
                    (*info & 0x10) >> 4 | (*info & 0xe0) >> 5
                } else {
                    (*info & 0x40) >> 5 | (*info & 0x80) >> 6
                };
                vlc_val = vlc.advance(*info & 7);
                // Two columns of two rows.
                let sig = (*info & 0x30) >> 4 | (*info & 0xc0) >> 2;
                let shift = row_shift + 4 * ((x as u32 & 4) + 2 * q as u32);
                state.sigma[which][x / 8] |= sig << shift;
            }

            let mut uvlc_mode = (qinf[0] & 8) >> 3 | (qinf[1] & 8) >> 2;
            if initial && uvlc_mode == 3 {
                run -= 2;
                uvlc_mode += u32::from(run == -1);
                if run < 0 {
                    run = mel.get_run();
                }
            }
            let (consumed_bits, mut u_q) = decode_uvlc(vlc_val, uvlc_mode, initial);
            vlc.advance(consumed_bits);
            if !initial {
                // Adds E^max where more than one coefficient of the quad is significant.
                for q in 0..2 {
                    let rho = qinf[q] & 0xf0;
                    if rho & rho.wrapping_sub(1) != 0 {
                        let above = if q == 0 { ls0 } else { line_state[quad + 1] };
                        let e = (above & 0x7f).max(line_state[quad + q + 1] & 0x7f);
                        // u_q has 1 added already.
                        u_q[q] += u32::from(e.saturating_sub(2));
                    }
                }
                ls0 = line_state[quad + 2];
                line_state[quad + 1] = 0;
                line_state[quad + 2] = 0;
            }
            if u_q[0] > max_u || u_q[1] > max_u {
                return false;
            }

            // The coefficients that are inside the code-block.
            let mut locs = 0xffu32;
            if x + 4 > width {
                locs >>= (x + 4 - width) << 1;
            }
            if y + 2 > height {
                locs &= 0x55;
            }
            if ((qinf[0] & 0xf0) >> 4 | (qinf[1] & 0xf0)) & !locs != 0 {
                return false;
            }

            for q in 0..2 {
                let info = qinf[q];
                for n in 0..4 {
                    // The place in the line state for the exponents: the second column of the
                    // quad counts for the next one.
                    let state_at = quad + usize::from(n >= 2);
                    if n == 2 {
                        line_state[state_at] = 0;
                    }
                    if info & (0x10 << n) == 0 {
                        continue;
                    }
                    let ms_val = magsgn.fetch();
                    let m_n = u_q[q] - ((info >> (12 + n)) & 1);
                    magsgn.advance(m_n);
                    let mut v_n = ms_val & ((1 << m_n) - 1);
                    v_n |= ((info >> (8 + n)) & 1) << m_n;
                    v_n |= 1;
                    // 2 * (mu - 1) + 0.5 becomes 2 * mu + 0.5, moved up to the bit planes. High
                    // bits get lost, as in the C code.
                    let value = ms_val << 31 | v_n.wrapping_add(2) << (p - 1);
                    let at = (y + (n & 1)) * width + x + 2 * q + n / 2;
                    if let Some(sample) = state.data.get_mut(at) {
                        *sample = value;
                    }
                    if n == 1 {
                        let e = (line_state[state_at] & 0x7f).max(bit_length(v_n));
                        line_state[state_at] = 0x80 | e;
                    } else if n == 3 {
                        line_state[state_at] = 0x80 | bit_length(v_n);
                    }
                }
                quad += 1;
            }
        }

        y += 2;
        if num_passes > 1 && y % 4 == 0 {
            let done = (y / 4 - 1) & 1;
            if num_passes > 2 {
                state.magnitude_refinement(&mut magref, y - 4, done);
            }
            state.make_membership(done);
            if y >= 8 {
                // The stripe before has all its neighbours now.
                let which = done ^ 1;
                state.add_next_stripe(which);
                state.significance_propagation(&mut sigprop, y - 8, which, u32::MAX);
                state.sigma[which][..width.div_ceil(8) + 1].fill(0);
            }
        }
    }

    if num_passes > 1 {
        let last = (height / 4) & 1;
        if matches!(height % 4, 1 | 2) {
            if num_passes > 2 {
                state.magnitude_refinement(&mut magref, height & !3, last);
            }
            state.make_membership(last);
        }
        let left = if height > 6 {
            ((height + 1) & 3) + 3
        } else {
            height
        };
        for y in (height - left..height).step_by(4) {
            let which = (y / 4) & 1;
            if height - y > 4 {
                state.add_next_stripe(which);
            }
            state.significance_propagation(&mut sigprop, y, which, row_pattern(height - y));
        }
    }

    // From sign and magnitude to two's complement.
    for (value, &coded) in t1.data.iter_mut().zip(state.data.iter()) {
        let magnitude = (coded & 0x7fff_ffff) as i32;
        *value = if coded >> 31 != 0 {
            -magnitude
        } else {
            magnitude
        };
    }
    true
}
