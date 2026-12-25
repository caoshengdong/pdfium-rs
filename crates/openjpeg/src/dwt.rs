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
// Copyright (c) 2007, Jonathan Ballard <dzonatas@dzonux.net>
// Copyright (c) 2007, Callum Lerwick <seg@haxxed.com>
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
// Ported from PDFium: third_party/libopenjpeg/src/dwt.c

//! The inverse wavelet transforms: the reversible 5-3 one and the irreversible 9-7 one.
//!
//! The C code has variants of each loop for vector instructions. Here all are plain loops over
//! small arrays of neighbouring rows or columns, with the arithmetic of the scalar C code.

use crate::intmath::{allocation_fits, uint_adds, uint_ceildivpow2, uint_subs};
use crate::sparse_array::{Layout, Region, SparseArray};
use crate::tcd::TileComponent;

/// The number of rows or columns that are transformed together.
const LANES: usize = 8;

#[expect(clippy::excessive_precision, reason = "as in the C code")]
mod factors {
    pub(super) const DWT_ALPHA: f32 = -1.586134342;
    pub(super) const DWT_BETA: f32 = -0.052980118;
    pub(super) const DWT_GAMMA: f32 = 0.882911075;
    pub(super) const DWT_DELTA: f32 = 0.443506852;
    pub(super) const K: f32 = 1.230174105;

    /// The historic value for `2 / invK`. With the right value, `invK`, conformance tests fail,
    /// says the C code, which compensates for the difference in the step sizes of the sub-bands.
    pub(super) const TWO_INVK: f32 = 1.625732422;
}
use factors::{DWT_ALPHA, DWT_BETA, DWT_DELTA, DWT_GAMMA, K, TWO_INVK};

/// `opj_dwt_decode`: the inverse 5-3 transform of a tile component up to a resolution.
pub(crate) fn decode(tilec: &mut TileComponent, numres: usize, whole_tile_decoding: bool) -> bool {
    if whole_tile_decoding {
        decode_whole(tilec, numres, Filter::Reversible)
    } else {
        decode_partial(tilec, numres, Filter::Reversible)
    }
}

/// `opj_dwt_decode_real`: the inverse 9-7 transform of a tile component up to a resolution. The
/// samples are the bits of floating-point numbers.
pub(crate) fn decode_real(
    tilec: &mut TileComponent,
    numres: usize,
    whole_tile_decoding: bool,
) -> bool {
    if whole_tile_decoding {
        decode_whole(tilec, numres, Filter::Irreversible)
    } else {
        decode_partial(tilec, numres, Filter::Irreversible)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    Reversible,
    Irreversible,
}

/// Samples of neighbouring rows or columns.
type Lanes = [i32; LANES];

fn zip<const N: usize>(a: [i32; N], b: [i32; N], f: impl Fn(i32, i32) -> i32) -> [i32; N] {
    std::array::from_fn(|k| f(a[k], b[k]))
}

/// `opj_dwt_max_resolution`: the largest width or height of the resolutions after the first.
fn max_resolution(tilec: &TileComponent, numres: usize) -> u32 {
    let dimensions = tilec.resolutions.iter().take(numres).skip(1);
    dimensions
        .map(|res| res.width().max(res.height()))
        .max()
        .unwrap_or(0)
}

/// Whether the C code can allocate its buffer for `count` positions of eight samples.
fn buffer_fits(count: u32) -> bool {
    count > 0 && allocation_fits(u64::from(count) * 32)
}

/// `opj_dwt_decode_tile` and `opj_dwt_decode_tile_97`.
fn decode_whole(tilec: &mut TileComponent, numres: usize, filter: Filter) -> bool {
    let w = tilec
        .last_resolution()
        .map_or(0, |res| res.width() as usize);
    if numres <= 1 || (w == 0 && filter == Filter::Reversible) {
        return true;
    }
    let max = max_resolution(tilec, numres);
    if !buffer_fits(max) {
        return false;
    }
    if w == 0 {
        return true;
    }
    // There are no samples when the component is empty.
    let Some(data) = tilec.data.as_deref_mut() else {
        return true;
    };
    let mut buffer: Vec<Lanes> = vec![[0; LANES]; max as usize];
    let mut line = vec![
        [0i32; 1];
        if filter == Filter::Reversible {
            max as usize
        } else {
            0
        }
    ];

    for pair in tilec.resolutions[..numres].windows(2) {
        let (lower, res) = (&pair[0], &pair[1]);
        let (sn_h, sn_v) = (lower.width() as usize, lower.height() as usize);
        let (rw, rh) = (res.width() as usize, res.height() as usize);
        let (odd_h, odd_v) = (res.x0 % 2 != 0, res.y0 % 2 != 0);
        // Damaged sizes cannot get here: the buffer has the size of the last resolution.
        let area = &mut data[..w * rh];

        // The rows
        match filter {
            Filter::Reversible => {
                for row in area.chunks_exact_mut(w) {
                    idwt53_row(&mut row[..rw], &mut line[..rw], sn_h, odd_h);
                }
            }
            Filter::Irreversible => {
                let wavelet = &mut buffer[..rw];
                for rows in area.chunks_mut(w * LANES) {
                    for (lane, row) in rows.chunks_exact(w).enumerate() {
                        for (from, i) in row[..sn_h].iter().zip(usize::from(odd_h)..) {
                            wavelet[2 * i - usize::from(odd_h)][lane] = *from;
                        }
                        for (from, i) in row[sn_h..rw].iter().zip(0..) {
                            wavelet[2 * i + usize::from(!odd_h)][lane] = *from;
                        }
                    }
                    idwt97(wavelet, &Windows::whole(sn_h, rw), odd_h);
                    for (lane, row) in rows.chunks_exact_mut(w).enumerate() {
                        for (to, from) in row[..rw].iter_mut().zip(wavelet.iter()) {
                            *to = from[lane];
                        }
                    }
                }
            }
        }

        // The columns
        for left in (0..rw).step_by(LANES) {
            let columns = LANES.min(rw - left);
            let load = |area: &[i32], y: usize| {
                let mut lanes = [0; LANES];
                let from = &area[y * w + left..];
                if columns == LANES {
                    lanes.copy_from_slice(&from[..LANES]);
                } else {
                    lanes[..columns].copy_from_slice(&from[..columns]);
                }
                lanes
            };
            let column = &mut buffer[..rh];
            match filter {
                Filter::Reversible => {
                    if !idwt53(|y| load(area, y), |y| load(area, sn_v + y), column, odd_v) {
                        continue;
                    }
                }
                Filter::Irreversible => {
                    for y in 0..sn_v {
                        column[2 * y + usize::from(odd_v)] = load(area, y);
                    }
                    for y in 0..rh - sn_v {
                        column[2 * y + usize::from(!odd_v)] = load(area, sn_v + y);
                    }
                    idwt97(column, &Windows::whole(sn_v, rh), odd_v);
                }
            }
            for (row, from) in area.chunks_exact_mut(w).zip(column.iter()) {
                let to = &mut row[left..left + columns];
                if columns == LANES {
                    to.copy_from_slice(from);
                } else {
                    to.copy_from_slice(&from[..columns]);
                }
            }
        }
    }
    true
}

/// `opj_idwt53_h`: the inverse 5-3 transform of one row, whose first `sn` samples are the low
/// band.
fn idwt53_row(row: &mut [i32], line: &mut [[i32; 1]], sn: usize, odd: bool) {
    let (low, high) = row.split_at(sn);
    if idwt53(|i| [low[i]], |i| [high[i]], line, odd) {
        row.copy_from_slice(line.as_flattened());
    }
}

/// `opj_idwt53_h_cas0`, `opj_idwt53_h_cas1` and their variants for columns: the inverse 5-3
/// transform. The first position is odd when `odd` is true, and belongs to the high band then.
/// Returns false when there is nothing to change.
///
/// Damaged data can overflow, and wraps then.
#[inline(always)]
fn idwt53<const N: usize>(
    low: impl Fn(usize) -> [i32; N],
    high: impl Fn(usize) -> [i32; N],
    out: &mut [[i32; N]],
    odd: bool,
) -> bool {
    let len = out.len();
    let predict = |s: [i32; N], a: [i32; N], b: [i32; N]| {
        let sum = zip(a, b, |a, b| a.wrapping_add(b).wrapping_add(2) >> 2);
        zip(s, sum, i32::wrapping_sub)
    };
    let predict_at_border =
        |s: [i32; N], d: [i32; N]| zip(s, d, |s, d| s.wrapping_sub(d.wrapping_add(1) >> 1));
    let update = |d: [i32; N], a: [i32; N], b: [i32; N]| {
        let sum = zip(a, b, |a, b| a.wrapping_add(b) >> 1);
        zip(d, sum, i32::wrapping_add)
    };
    let add = |a: [i32; N], b: [i32; N]| zip(a, b, i32::wrapping_add);
    if !odd {
        // The left-most sample is on an even coordinate.
        if len < 2 {
            return false;
        }
        let mut d = high(0);
        let mut s = predict_at_border(low(0), d);
        let mut i = 0;
        let mut j = 1;
        while i + 3 < len {
            let next_d = high(j);
            let next_s = predict(low(j), d, next_d);
            out[i] = s;
            out[i + 1] = update(d, s, next_s);
            (d, s) = (next_d, next_s);
            i += 2;
            j += 1;
        }
        out[i] = s;
        if !len.is_multiple_of(2) {
            out[len - 1] = predict_at_border(low((len - 1) / 2), d);
            out[len - 2] = update(d, s, out[len - 1]);
        } else {
            out[len - 1] = add(d, s);
        }
        return true;
    }
    // The left-most sample is on an odd coordinate.
    match len {
        0 => return false,
        1 => out[0] = high(0).map(|value| value / 2),
        2 => {
            out[1] = predict_at_border(low(0), high(0));
            out[0] = add(high(0), out[1]);
        }
        _ => {
            let mut d = high(1);
            let mut s = predict(low(0), high(0), d);
            out[0] = add(high(0), s);
            let mut i = 1;
            let mut j = 1;
            while i < len - 2 - usize::from(len.is_multiple_of(2)) {
                let next_d = high(j + 1);
                let next_s = predict(low(j), d, next_d);
                out[i] = s;
                out[i + 1] = update(d, next_s, s);
                (d, s) = (next_d, next_s);
                i += 2;
                j += 1;
            }
            out[i] = s;
            if len.is_multiple_of(2) {
                let last = predict_at_border(low(len / 2 - 1), d);
                out[len - 2] = update(d, last, s);
                out[len - 1] = last;
            } else {
                out[len - 1] = add(d, s);
            }
        }
    }
    true
}

/// The parts of the low and the high band that take part in a transform.
#[derive(Debug, Clone, Copy)]
struct Windows {
    /// The sizes of the bands.
    sn: usize,
    dn: usize,
    low: (usize, usize),
    high: (usize, usize),
}

impl Windows {
    fn whole(sn: usize, len: usize) -> Windows {
        Windows {
            sn,
            dn: len - sn,
            low: (0, sn),
            high: (0, len - sn),
        }
    }
}

/// `opj_v8dwt_decode`: the inverse 9-7 transform of interleaved samples.
fn idwt97(wavelet: &mut [Lanes], windows: &Windows, odd: bool) {
    let Windows { sn, dn, low, high } = *windows;
    // The positions of the first samples of the bands
    let (a, b) = if !odd {
        if dn == 0 && sn <= 1 {
            return;
        }
        (0, 1)
    } else {
        if sn == 0 && dn <= 1 {
            return;
        }
        (1, 0)
    };
    // The low band has `low_pairs` samples with a sample of the high band at the right.
    let low_pairs = sn.min(dn.saturating_sub(a));
    let high_pairs = dn.min(sn.saturating_sub(b));
    scale(wavelet, a, low, K);
    scale(wavelet, b, high, TWO_INVK);
    lift(wavelet, b, a, low, low_pairs, -DWT_DELTA);
    lift(wavelet, a, b, high, high_pairs, -DWT_GAMMA);
    lift(wavelet, b, a, low, low_pairs, -DWT_BETA);
    lift(wavelet, a, b, high, high_pairs, -DWT_ALPHA);
}

/// `opj_v8dwt_decode_step1`.
fn scale(wavelet: &mut [Lanes], first: usize, (start, end): (usize, usize), c: f32) {
    for i in start..end {
        let lanes = &mut wavelet[first + 2 * i];
        *lanes = lanes.map(|value| (f32::from_bits(value as u32) * c).to_bits() as i32);
    }
}

/// `opj_v8dwt_decode_step2`: adds the neighbours in the other band, times a factor.
fn lift(
    wavelet: &mut [Lanes],
    neighbours: usize,
    first: usize,
    (start, end): (usize, usize),
    pairs: usize,
    c: f32,
) {
    let f = |value: i32| f32::from_bits(value as u32);
    let left_of = |i: usize| {
        if i == 0 {
            neighbours
        } else {
            first + 2 * i - 1
        }
    };
    let last = end.min(pairs);
    if start < last {
        let mut left = wavelet[left_of(start)];
        for i in start..last {
            let at = first + 2 * i;
            let right = wavelet[at + 1];
            let sums: [f32; LANES] = std::array::from_fn(|k| (f(left[k]) + f(right[k])) * c);
            let lanes = &mut wavelet[at];
            *lanes = std::array::from_fn(|k| (f(lanes[k]) + sums[k]).to_bits() as i32);
            left = right;
        }
    }
    if pairs < end && start < end {
        // The last sample has no neighbour at the right.
        let left = wavelet[left_of(end - 1)];
        let c = c + c;
        let lanes = &mut wavelet[first + 2 * (end - 1)];
        *lanes = std::array::from_fn(|k| (f(lanes[k]) + f(left[k]) * c).to_bits() as i32);
    }
}

/// `opj_dwt_decode_partial_1`: the inverse 5-3 transform of interleaved samples in the windows.
fn idwt53_partial(a: &mut [Lanes], windows: &Windows, odd: bool) {
    let Windows { sn, dn, low, high } = *windows;
    // The number `i - back`, limited to a band of `count` samples
    let at =
        |i: usize, back: usize, count: usize| i.saturating_sub(back).min(count.saturating_sub(1));
    if !odd {
        if dn == 0 && sn <= 1 {
            return;
        }
        for i in low.0..low.1 {
            let (d0, d1) = (a[2 * at(i, 1, dn) + 1], a[2 * at(i, 0, dn) + 1]);
            let sum = zip(d0, d1, |x, y| x.wrapping_add(y).wrapping_add(2) >> 2);
            a[2 * i] = zip(a[2 * i], sum, i32::wrapping_sub);
        }
        for i in high.0..high.1 {
            let (s0, s1) = (a[2 * at(i, 0, sn)], a[2 * at(i + 1, 0, sn)]);
            let sum = zip(s0, s1, |x, y| x.wrapping_add(y) >> 1);
            a[2 * i + 1] = zip(a[2 * i + 1], sum, i32::wrapping_add);
        }
    } else if sn == 0 && dn == 1 {
        a[0] = a[0].map(|value| value / 2);
    } else {
        for i in low.0..low.1 {
            let (d0, d1) = (a[2 * at(i, 0, dn)], a[2 * at(i + 1, 0, dn)]);
            let sum = zip(d0, d1, |x, y| x.wrapping_add(y).wrapping_add(2) >> 2);
            a[2 * i + 1] = zip(a[2 * i + 1], sum, i32::wrapping_sub);
        }
        for i in high.0..high.1 {
            let (s0, s1) = (a[2 * at(i, 0, sn) + 1], a[2 * at(i, 1, sn) + 1]);
            let sum = zip(s0, s1, |x, y| x.wrapping_add(y) >> 1);
            a[2 * i] = zip(a[2 * i], sum, i32::wrapping_add);
        }
    }
}

/// `opj_dwt_get_band_coordinates` in one direction: maps a coordinate of the tile component to a
/// sub-band, equation B-15 of the standard.
fn band_coordinate(numresolutions: u32, resno: u32, at: u32, high: u32) -> u32 {
    // The number of decompositions for this band, table F-1
    let nb = numresolutions - resno.max(1);
    if nb == 0 {
        return at;
    }
    let offset = (1 << (nb - 1)) * high;
    if at <= offset {
        0
    } else {
        uint_ceildivpow2(at - offset, nb)
    }
}

/// The windows of the bands of a resolution in one direction, and the part of the resolution
/// that they affect.
struct PartialSpan {
    windows: Windows,
    start: u32,
    end: u32,
}

impl PartialSpan {
    /// `window` is the window of interest in the tile component, `origins` has the starts of the
    /// two bands, `sizes` the size of the lower resolution and of this one.
    fn new(
        [numresolutions, resno]: [u32; 2],
        window: (u32, u32),
        origins: (i32, i32),
        sizes: (u32, u32),
        odd: bool,
        filter: Filter,
    ) -> PartialSpan {
        // The largest extensions in tables F.2 and F.3 of the standard
        let filter_width = if filter == Filter::Reversible { 2 } else { 4 };
        let (sn, dn) = (sizes.0, sizes.1 - sizes.0);
        let part = |high: u32, origin: i32, size: u32| {
            let start = band_coordinate(numresolutions, resno, window.0, high);
            let end = band_coordinate(numresolutions, resno, window.1, high);
            // Relative to the tile, and with the margin of `opj_dwt_segment_grow`
            let start = uint_subs(uint_subs(start, origin as u32), filter_width);
            let end = uint_adds(uint_subs(end, origin as u32), filter_width).min(size);
            (start, end)
        };
        let low = part(0, origins.0, sn);
        let high = part(1, origins.1, dn);
        let (even_band, odd_band) = if odd { (high, low) } else { (low, high) };
        let usizes = |(start, end): (u32, u32)| (start as usize, end as usize);
        PartialSpan {
            windows: Windows {
                sn: sn as usize,
                dn: dn as usize,
                low: usizes(low),
                high: usizes(high),
            },
            start: (2 * even_band.0).min(2 * odd_band.0 + 1),
            end: (2 * even_band.1).max(2 * odd_band.1 + 1).min(sizes.1),
        }
    }
}

/// `opj_dwt_init_sparse_array`: puts the decoded code-blocks into a sparse array.
fn init_sparse_array(tilec: &TileComponent, numres: usize) -> Option<SparseArray> {
    let last = tilec.resolutions.get(numres.checked_sub(1)?)?;
    let (w, h) = (last.width(), last.height());
    let mut sa = SparseArray::new(w, h, w.min(64), h.min(64))?;
    for (resno, res) in tilec.resolutions[..numres].iter().enumerate() {
        for band in &res.bands {
            let (mut left, mut top) = (0, 0);
            if let Some(lower) = resno
                .checked_sub(1)
                .and_then(|lower| tilec.resolutions.get(lower))
            {
                left = if band.bandno & 1 != 0 {
                    lower.width()
                } else {
                    0
                };
                top = if band.bandno & 2 != 0 {
                    lower.height()
                } else {
                    0
                };
            }
            for precinct in band.precincts.values() {
                for cblk in precinct.cblks.iter().flatten() {
                    let Some(data) = &cblk.decoded_data else {
                        continue;
                    };
                    let x0 = (cblk.x0 - band.x0) as u32 + left;
                    let y0 = (cblk.y0 - band.y0) as u32 + top;
                    let region = Region {
                        x0,
                        y0,
                        x1: x0 + cblk.width(),
                        y1: y0 + cblk.height(),
                    };
                    let line_stride = cblk.width() as usize;
                    sa.write(
                        region,
                        data,
                        Layout {
                            offset: 0,
                            col_stride: 1,
                            line_stride,
                        },
                    );
                }
            }
        }
    }
    Some(sa)
}

/// `opj_dwt_decode_partial_tile` and `opj_dwt_decode_partial_97`: transforms only what the
/// window of interest needs.
fn decode_partial(tilec: &mut TileComponent, numres: usize, filter: Filter) -> bool {
    let Some(last) = numres
        .checked_sub(1)
        .and_then(|last| tilec.resolutions.get(last))
    else {
        return false;
    };
    if last.x0 == last.x1 || last.y0 == last.y1 {
        return true;
    }
    let Some(mut sa) = init_sparse_array(tilec, numres) else {
        return false;
    };
    if numres > 1 {
        let max = max_resolution(tilec, numres);
        if !buffer_fits(max) {
            return false;
        }
        let mut buffer: Vec<Lanes> = vec![[0; LANES]; max as usize];
        let numresolutions = tilec.resolutions.len() as u32;
        for (resno, pair) in (1..).zip(tilec.resolutions[..numres].windows(2)) {
            let (lower, res) = (&pair[0], &pair[1]);
            let (odd_h, odd_v) = (res.x0 % 2 != 0, res.y0 % 2 != 0);
            // The bands are HL, LH and HH.
            let [hl, lh, _] = res.bands.as_slice() else {
                return false;
            };
            let level = [numresolutions, resno];
            let hor = PartialSpan::new(
                level,
                (tilec.win_x0, tilec.win_x1),
                (lh.x0, hl.x0),
                (lower.width(), res.width()),
                odd_h,
                filter,
            );
            let ver = PartialSpan::new(
                level,
                (tilec.win_y0, tilec.win_y1),
                (hl.y0, lh.y0),
                (lower.height(), res.height()),
                odd_v,
                filter,
            );
            decode_partial_rows(
                &mut sa,
                &mut buffer,
                &hor,
                &ver,
                res.height(),
                odd_h,
                filter,
            );
            decode_partial_columns(&mut sa, &mut buffer, &hor, &ver, odd_v, filter);
        }
    }
    let Some(last) = tilec.resolutions.get(numres - 1) else {
        return false;
    };
    let region = Region {
        x0: last.win_x0.wrapping_sub(last.x0 as u32),
        y0: last.win_y0.wrapping_sub(last.y0 as u32),
        x1: last.win_x1.wrapping_sub(last.x0 as u32),
        y1: last.win_y1.wrapping_sub(last.y0 as u32),
    };
    if let Some(data_win) = tilec.data_win.as_deref_mut() {
        let line_stride = last.win_x1.wrapping_sub(last.win_x0) as usize;
        sa.read(
            region,
            data_win,
            Layout {
                offset: 0,
                col_stride: 1,
                line_stride,
            },
        );
    }
    true
}

fn decode_partial_rows(
    sa: &mut SparseArray,
    buffer: &mut [Lanes],
    hor: &PartialSpan,
    ver: &PartialSpan,
    rh: u32,
    odd: bool,
    filter: Filter,
) {
    let windows = &hor.windows;
    // The rows of the bands that are needed
    let low = (ver.windows.low.0 as u32, ver.windows.low.1 as u32);
    let sn = ver.windows.sn as u32;
    let high = (
        ver.windows.high.0 as u32 + sn,
        ver.windows.high.1 as u32 + sn,
    );
    let mut y = 0;
    while y < rh {
        let rows = (rh - y).min(LANES as u32);
        let last = y + rows - 1;
        // The C code decides this for each row of the 5-3 transform. A row that is not needed
        // has no influence on the result.
        if (last >= low.0 && y < low.1) || (last >= high.0 && y < high.1) {
            for lane in 0..rows {
                let line = y + lane;
                let mut read = |(start, end): (usize, usize), from: usize, first: usize| {
                    let region = Region {
                        x0: (from + start) as u32,
                        y0: line,
                        x1: (from + end) as u32,
                        y1: line + 1,
                    };
                    let offset = (first + 2 * start) * LANES + lane as usize;
                    let layout = Layout {
                        offset,
                        col_stride: 2 * LANES,
                        line_stride: 0,
                    };
                    sa.read(region, buffer.as_flattened_mut(), layout);
                };
                read(windows.low, 0, usize::from(odd));
                read(windows.high, windows.sn, usize::from(!odd));
            }
            transform(buffer, windows, odd, filter);
            let region = Region {
                x0: hor.start,
                y0: y,
                x1: hor.end,
                y1: y + rows,
            };
            let offset = hor.start as usize * LANES;
            let layout = Layout {
                offset,
                col_stride: LANES,
                line_stride: 1,
            };
            sa.write(region, buffer.as_flattened(), layout);
        }
        y += rows;
    }
}

fn decode_partial_columns(
    sa: &mut SparseArray,
    buffer: &mut [Lanes],
    hor: &PartialSpan,
    ver: &PartialSpan,
    odd: bool,
    filter: Filter,
) {
    let windows = &ver.windows;
    let mut x = hor.start;
    while x < hor.end {
        let columns = (hor.end - x).min(LANES as u32);
        let mut read = |(start, end): (usize, usize), from: usize, first: usize| {
            let region = Region {
                x0: x,
                y0: (from + start) as u32,
                x1: x + columns,
                y1: (from + end) as u32,
            };
            let offset = (first + 2 * start) * LANES;
            let layout = Layout {
                offset,
                col_stride: 1,
                line_stride: 2 * LANES,
            };
            sa.read(region, buffer.as_flattened_mut(), layout);
        };
        read(windows.low, 0, usize::from(odd));
        read(windows.high, windows.sn, usize::from(!odd));
        transform(buffer, windows, odd, filter);
        let region = Region {
            x0: x,
            y0: ver.start,
            x1: x + columns,
            y1: ver.end,
        };
        let offset = ver.start as usize * LANES;
        let layout = Layout {
            offset,
            col_stride: 1,
            line_stride: LANES,
        };
        sa.write(region, buffer.as_flattened(), layout);
        x += columns;
    }
}

fn transform(buffer: &mut [Lanes], windows: &Windows, odd: bool, filter: Filter) {
    match filter {
        Filter::Reversible => idwt53_partial(buffer, windows, odd),
        Filter::Irreversible => idwt97(buffer, windows, odd),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The forward 5-3 transform, by its definition in the standard.
    fn forward(x: &[i32], odd: bool) -> (Vec<i32>, Vec<i32>) {
        let n = x.len() as i64;
        let start = i64::from(odd);
        // Mirrors at the borders.
        let at = |y: &[i32], i: i64| {
            let mut k = i - start;
            while !(0..n).contains(&k) {
                k = if k < 0 { -k } else { 2 * (n - 1) - k };
            }
            y[k as usize]
        };
        let mut y = x.to_vec();
        for i in (start..start + n).filter(|i| i % 2 != 0) {
            y[(i - start) as usize] -= (at(x, i - 1) + at(x, i + 1)) >> 1;
        }
        let high = y.clone();
        for i in (start..start + n).filter(|i| i % 2 == 0) {
            y[(i - start) as usize] += (at(&high, i - 1) + at(&high, i + 1) + 2) >> 2;
        }
        let part = |parity: i64| {
            let positions = (start..start + n).filter(move |i| i % 2 == parity);
            positions.map(|i| y[(i - start) as usize]).collect()
        };
        (part(0), part(1))
    }

    #[test]
    fn inverse_53_restores_the_samples() {
        for len in 2..40usize {
            for odd in [false, true] {
                let x: Vec<i32> = (0..len)
                    .map(|i| ((i * 7919 + len * 31) % 511) as i32 - 255)
                    .collect();
                let (low, high) = forward(&x, odd);
                let mut row = [low.clone(), high.clone()].concat();
                let mut line = vec![[0]; len];
                idwt53_row(&mut row, &mut line, low.len(), odd);
                assert_eq!(row, x, "{len} {odd}");

                let mut lanes = vec![[0; LANES]; len];
                for (i, value) in low.iter().enumerate() {
                    lanes[2 * i + usize::from(odd)] = [*value; LANES];
                }
                for (i, value) in high.iter().enumerate() {
                    lanes[2 * i + usize::from(!odd)] = [*value; LANES];
                }
                idwt53_partial(&mut lanes, &Windows::whole(low.len(), len), odd);
                assert!(
                    lanes.iter().zip(&x).all(|(a, b)| *a == [*b; LANES]),
                    "{len} {odd}"
                );
            }
        }
    }
}
