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
// Copyright (c) 2006-2007, Parvatha Elangovan
// Copyright (c) 2008, 2011-2012, Centre National d'Etudes Spatiales (CNES), FR
// Copyright (c) 2012, CS Systemes d'Information, France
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
// Ported from PDFium: third_party/libopenjpeg/src/tcd.c
// Ported from PDFium: third_party/libopenjpeg/src/tcd.h

//! The tile decoder: builds the resolutions, sub-bands, precincts and code-blocks of a tile, and
//! runs the steps of the decoding.

use std::collections::BTreeMap;

use crate::dwt;
use crate::image::{Image, alloc_samples};
use crate::intmath::{
    allocation_fits, int_ceildiv, int_ceildivpow2, int_floordivpow2, int64_ceildivpow2, uint_adds,
    uint_ceildiv, uint_ceildivpow2, uint_subs,
};
use crate::j2k::{CodingParameters, TileCodingParameters, cblksty};
use crate::mct;
use crate::t1;
use crate::t2::{self, PackedHeaders};
use crate::tgt::TagTree;

/// The sizes of `opj_tcd_precinct_t` and `opj_tcd_cblk_dec_t` where pointers have 64 bits. The
/// C code refuses a tile when an array of them does not fit an allocation.
const SIZEOF_PRECINCT: u64 = 56;
const SIZEOF_CODE_BLOCK: u64 = 88;

/// `opj_tcd_seg_data_chunk_t`: a part of the tile data that belongs to a code-block.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Chunk {
    pub(crate) offset: usize,
    pub(crate) len: usize,
}

impl Chunk {
    pub(crate) fn slice<'a>(&self, tile_data: &'a [u8]) -> &'a [u8] {
        tile_data
            .get(self.offset..self.offset + self.len)
            .unwrap_or(&[])
    }
}

/// `opj_tcd_seg_t`: a number of consecutive coding passes, without termination of the
/// arithmetic decoder between them.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Segment {
    /// The size of the data.
    pub(crate) len: u32,
    /// The number of passes, including those of packets that are skipped.
    pub(crate) numpasses: u32,
    /// The number of passes to decode.
    pub(crate) real_num_passes: u32,
    pub(crate) maxpasses: u32,
    /// The number of new passes in the current packet.
    pub(crate) numnewpasses: u32,
    /// The size of the data in the current packet.
    pub(crate) newlen: u32,
}

/// `opj_tcd_cblk_dec_t`: a code-block.
#[derive(Debug, Clone, Default)]
pub(crate) struct CodeBlock {
    pub(crate) segs: Vec<Segment>,
    pub(crate) chunks: Vec<Chunk>,
    pub(crate) x0: i32,
    pub(crate) y0: i32,
    pub(crate) x1: i32,
    pub(crate) y1: i32,
    /// `Mb`: the largest number of bit planes in the sub-band, equation E-2 of the standard.
    pub(crate) mb: u32,
    /// `Mb - P` of B.10.5 of the standard.
    pub(crate) numbps: u32,
    /// The number of bits for lengths in the current packet.
    pub(crate) numlenbits: u32,
    /// The number of passes in the current packet.
    pub(crate) numnewpasses: u32,
    /// The number of segments, including those of packets that are skipped.
    pub(crate) numsegs: u32,
    /// The number of segments to decode.
    pub(crate) real_num_segs: u32,
    /// The decoded code-block, only when a part of the tile is decoded.
    pub(crate) decoded_data: Option<Vec<i32>>,
    /// Whether the data is corrupted.
    pub(crate) corrupted: bool,
}

impl CodeBlock {
    pub(crate) fn width(&self) -> u32 {
        (self.x1 - self.x0).max(0) as u32
    }

    pub(crate) fn height(&self) -> u32 {
        (self.y1 - self.y0).max(0) as u32
    }
}

/// `opj_tcd_precinct_t`.
#[derive(Debug)]
pub(crate) struct Precinct {
    pub(crate) x0: i32,
    pub(crate) y0: i32,
    pub(crate) x1: i32,
    pub(crate) y1: i32,
    /// The number of code-blocks in a row.
    cw: u32,
    /// The start of the first code-block, and the exponents of their size.
    tlcblkxstart: i32,
    tlcblkystart: i32,
    cblkwidthexpn: u32,
    cblkheightexpn: u32,
    /// The code-blocks for which a packet had data.
    pub(crate) cblks: Vec<Option<Box<CodeBlock>>>,
    /// The inclusion tree. None when there are no code-blocks.
    pub(crate) incltree: Option<TagTree>,
    /// The tree of the zero bit planes.
    pub(crate) imsbtree: Option<TagTree>,
}

impl Precinct {
    /// Prepares for the first layer.
    pub(crate) fn reset(&mut self) {
        for tree in [&mut self.incltree, &mut self.imsbtree]
            .into_iter()
            .flatten()
        {
            tree.reset();
        }
        for cblk in self.cblks.iter_mut().flatten() {
            cblk.numsegs = 0;
            cblk.real_num_segs = 0;
        }
    }

    /// A code-block, which is created when it is needed for the first time.
    pub(crate) fn code_block_mut(&mut self, cblkno: usize) -> Option<&mut CodeBlock> {
        let entry = self.cblks.get_mut(cblkno)?;
        Some(entry.get_or_insert_with(|| {
            let column = (cblkno as u32 % self.cw) as i32;
            let row = (cblkno as u32 / self.cw) as i32;
            // Not outside of the precinct, so this does not overflow.
            let xstart = self.tlcblkxstart + column * (1 << self.cblkwidthexpn);
            let ystart = self.tlcblkystart + row * (1 << self.cblkheightexpn);
            Box::new(CodeBlock {
                x0: xstart.max(self.x0),
                y0: ystart.max(self.y0),
                x1: xstart.saturating_add(1 << self.cblkwidthexpn).min(self.x1),
                y1: ystart.saturating_add(1 << self.cblkheightexpn).min(self.y1),
                ..CodeBlock::default()
            })
        }))
    }
}

/// How a sub-band is divided into precincts and code-blocks.
#[derive(Debug, Clone, Copy, Default)]
struct Partition {
    /// The number of precincts in a row and in a column.
    pw: u32,
    ph: u32,
    /// The start of the first precinct.
    tlcbgxstart: i32,
    tlcbgystart: i32,
    /// The exponents of the size of a precinct.
    cbgwidthexpn: u32,
    cbgheightexpn: u32,
    /// The exponents of the size of a code-block.
    cblkwidthexpn: u32,
    cblkheightexpn: u32,
}

/// `opj_tcd_band_t`: a sub-band.
///
/// The C code builds all precincts and code-blocks of a tile in advance. Here they are created
/// when a packet has data for them, so that a short file with a large tile stays small.
#[derive(Debug, Default)]
pub(crate) struct Band {
    pub(crate) x0: i32,
    pub(crate) y0: i32,
    pub(crate) x1: i32,
    pub(crate) y1: i32,
    /// 0 for LL, 1 for HL, 2 for LH, 3 for HH.
    pub(crate) bandno: u32,
    /// The precincts for which a packet had data.
    pub(crate) precincts: BTreeMap<u32, Precinct>,
    pub(crate) numbps: i32,
    pub(crate) stepsize: f32,
    partition: Partition,
    /// The part of the sub-band that the window of interest needs: left, top, right, bottom.
    interest: [u32; 4],
}

impl Band {
    /// `opj_tcd_is_band_empty`.
    pub(crate) fn is_empty(&self) -> bool {
        self.x1 == self.x0 || self.y1 == self.y0
    }

    pub(crate) fn precinct_count(&self) -> u32 {
        // Checked when the sub-band was created.
        self.partition.pw * self.partition.ph
    }

    /// `opj_tcd_is_subband_area_of_interest` for a rectangle in the sub-band.
    pub(crate) fn is_of_interest(&self, [x0, y0, x1, y1]: [i32; 4]) -> bool {
        let [tbx0, tby0, tbx1, tby1] = self.interest;
        (x0 as u32) < tbx1 && (y0 as u32) < tby1 && x1 as u32 > tbx0 && y1 as u32 > tby0
    }

    /// The borders of a precinct: left, top, right, bottom.
    pub(crate) fn precinct_area(&self, precno: u32) -> [i32; 4] {
        let p = &self.partition;
        let column = precno.checked_rem(p.pw).unwrap_or(0) as i32;
        let row = precno.checked_div(p.pw).unwrap_or(0) as i32;
        // The sums can overflow at the end of the grid only, where the C code depends on
        // wrapping. The smaller border of the sub-band counts there.
        let xstart = p
            .tlcbgxstart
            .saturating_add(column.saturating_mul(1 << p.cbgwidthexpn));
        let ystart = p
            .tlcbgystart
            .saturating_add(row.saturating_mul(1 << p.cbgheightexpn));
        [
            xstart.max(self.x0),
            ystart.max(self.y0),
            xstart.saturating_add(1 << p.cbgwidthexpn).min(self.x1),
            ystart.saturating_add(1 << p.cbgheightexpn).min(self.y1),
        ]
    }

    /// The number of code-blocks in a row and in a column of a precinct with these borders,
    /// and the start of the first one.
    fn code_block_grid(&self, [x0, y0, x1, y1]: [i32; 4]) -> (u32, u32, i32, i32) {
        let p = &self.partition;
        let (w, h) = (p.cblkwidthexpn as i32, p.cblkheightexpn as i32);
        let xstart = int_floordivpow2(x0, w) << w;
        let ystart = int_floordivpow2(y0, h) << h;
        // The end is at most the end of the precinct, whose start the C code has checked.
        let cw = int_ceildivpow2(x1, w).wrapping_sub(xstart >> w) as u32;
        let ch = int_ceildivpow2(y1, h).wrapping_sub(ystart >> h) as u32;
        (cw, ch, xstart, ystart)
    }

    /// The checks of `opj_tcd_init_tile` for the number of code-blocks in each precinct.
    fn check_code_blocks(&self) -> bool {
        let p = &self.partition;
        let fits = |count: u64| {
            let bytes = count * SIZEOF_CODE_BLOCK;
            bytes <= u64::from(u32::MAX) && allocation_fits(bytes)
        };
        // The number in a whole precinct. A partial one has at most as many.
        let exponent = (p.cbgwidthexpn - p.cblkwidthexpn) + (p.cbgheightexpn - p.cblkheightexpn);
        if fits(1 << exponent) {
            return true;
        }
        // Precincts of this size are few.
        (0..self.precinct_count()).all(|precno| {
            let (cw, ch, _, _) = self.code_block_grid(self.precinct_area(precno));
            fits(u64::from(cw) * u64::from(ch))
        })
    }

    /// A precinct, which is created when it is needed for the first time.
    pub(crate) fn precinct_mut(&mut self, precno: u32) -> Option<&mut Precinct> {
        if precno >= self.precinct_count() {
            return None;
        }
        if !self.precincts.contains_key(&precno) {
            let area = self.precinct_area(precno);
            let (cw, ch, tlcblkxstart, tlcblkystart) = self.code_block_grid(area);
            let count = cw.checked_mul(ch)?;
            let precinct = Precinct {
                x0: area[0],
                y0: area[1],
                x1: area[2],
                y1: area[3],
                cw,
                tlcblkxstart,
                tlcblkystart,
                cblkwidthexpn: self.partition.cblkwidthexpn,
                cblkheightexpn: self.partition.cblkheightexpn,
                cblks: vec![None; count as usize],
                incltree: TagTree::new(cw, ch),
                imsbtree: TagTree::new(cw, ch),
            };
            self.precincts.insert(precno, precinct);
        }
        self.precincts.get_mut(&precno)
    }
}

/// `opj_tcd_resolution_t`.
#[derive(Debug, Default)]
pub(crate) struct Resolution {
    pub(crate) x0: i32,
    pub(crate) y0: i32,
    pub(crate) x1: i32,
    pub(crate) y1: i32,
    /// One sub-band for the lowest resolution, otherwise three.
    pub(crate) bands: Vec<Band>,
    /// The part in the window of interest, only when a part of the tile is decoded.
    pub(crate) win_x0: u32,
    pub(crate) win_y0: u32,
    pub(crate) win_x1: u32,
    pub(crate) win_y1: u32,
}

impl Resolution {
    pub(crate) fn width(&self) -> u32 {
        (self.x1 - self.x0) as u32
    }

    pub(crate) fn height(&self) -> u32 {
        (self.y1 - self.y0) as u32
    }
}

/// `opj_tcd_tilecomp_t`: a component of the tile.
#[derive(Debug, Default)]
pub(crate) struct TileComponent {
    pub(crate) x0: i32,
    pub(crate) y0: i32,
    pub(crate) x1: i32,
    pub(crate) y1: i32,
    /// The number of resolutions to decode.
    pub(crate) minimum_num_resolutions: u32,
    pub(crate) resolutions: Vec<Resolution>,
    /// The samples of the highest resolution to decode.
    pub(crate) data: Option<Vec<i32>>,
    /// The samples in the window of interest, only when a part of the tile is decoded.
    pub(crate) data_win: Option<Vec<i32>>,
    /// The part in the window of interest, only when a part of the tile is decoded.
    pub(crate) win_x0: u32,
    pub(crate) win_y0: u32,
    pub(crate) win_x1: u32,
    pub(crate) win_y1: u32,
}

impl TileComponent {
    /// The highest resolution to decode.
    pub(crate) fn last_resolution(&self) -> Option<&Resolution> {
        self.resolutions
            .get((self.minimum_num_resolutions as usize).checked_sub(1)?)
    }
}

/// `opj_tcd_tile_t`, and the part of `opj_tcd_t` that belongs to one tile.
#[derive(Debug, Default)]
pub(crate) struct Tile {
    pub(crate) comps: Vec<TileComponent>,
    /// Whether the whole tile is decoded, or just the window of interest.
    pub(crate) whole_tile_decoding: bool,
}

/// The window of interest in the reference grid.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Window {
    pub(crate) x0: u32,
    pub(crate) y0: u32,
    pub(crate) x1: u32,
    pub(crate) y1: u32,
}

impl Tile {
    /// `opj_tcd_init_decode_tile`: builds a tile. None when its sizes are not supported.
    pub(crate) fn new(
        image: &mut Image,
        cp: &CodingParameters,
        tcp: &TileCodingParameters,
        tileno: u32,
    ) -> Option<Tile> {
        let (p, q) = (tileno % cp.tw, tileno / cp.tw);
        // The borders are signed numbers in the C code, which refuses large ones.
        let borders = |origin: u32, number: u32, size: u32, start: u32, end: u32| {
            // Not greater than the end of the image, so this does not overflow.
            let t0 = origin.wrapping_add(number.wrapping_mul(size));
            let from = t0.max(start) as i32;
            let to = uint_adds(t0, size).min(end) as i32;
            (from >= 0 && to > from).then_some((from, to))
        };
        let (tile_x0, tile_x1) = borders(cp.tx0, p, cp.tdx, image.x0, image.x1)?;
        let (tile_y0, tile_y1) = borders(cp.ty0, q, cp.tdy, image.y0, image.y1)?;
        if tcp.tccps.first()?.numresolutions == 0 {
            return None;
        }

        let mut comps = Vec::with_capacity(image.comps.len());
        for (comp, tccp) in image.comps.iter_mut().zip(tcp.tccps.iter()) {
            comp.resno_decoded = 0;
            let mut tilec = TileComponent {
                x0: int_ceildiv(tile_x0, comp.dx as i32),
                y0: int_ceildiv(tile_y0, comp.dy as i32),
                x1: int_ceildiv(tile_x1, comp.dx as i32),
                y1: int_ceildiv(tile_y1, comp.dy as i32),
                minimum_num_resolutions: if tccp.numresolutions < cp.reduce {
                    1
                } else {
                    tccp.numresolutions - cp.reduce
                },
                ..TileComponent::default()
            };
            let mut stepsizes = tccp.stepsizes.iter();
            for resno in 0..tccp.numresolutions {
                let level_no = tccp.numresolutions - 1 - resno;
                let level = level_no as i32;
                let mut res = Resolution {
                    x0: int_ceildivpow2(tilec.x0, level),
                    y0: int_ceildivpow2(tilec.y0, level),
                    x1: int_ceildivpow2(tilec.x1, level),
                    y1: int_ceildivpow2(tilec.y1, level),
                    ..Resolution::default()
                };
                // Table A-21 and B.6 of the standard.
                let pdx = *tccp.prcw.get(resno as usize)?;
                let pdy = *tccp.prch.get(resno as usize)?;
                let tl_prc_x_start = int_floordivpow2(res.x0, pdx as i32) << pdx;
                let tl_prc_y_start = int_floordivpow2(res.y0, pdy as i32) << pdy;
                let end = |border: i32, pd: u32| {
                    let end = (int_ceildivpow2(border, pd as i32) as u32) << pd;
                    i32::try_from(end).ok()
                };
                let br_prc_x_end = end(res.x1, pdx)?;
                let br_prc_y_end = end(res.y1, pdy)?;
                let pw = if res.x0 == res.x1 {
                    0
                } else {
                    (br_prc_x_end - tl_prc_x_start) >> pdx
                };
                let ph = if res.y0 == res.y1 {
                    0
                } else {
                    (br_prc_y_end - tl_prc_y_start) >> pdy
                };
                let nb_precincts = (pw as u32).checked_mul(ph as u32)?;
                let precincts_size = u64::from(nb_precincts) * SIZEOF_PRECINCT;
                if precincts_size > u64::from(u32::MAX) || !allocation_fits(precincts_size) {
                    return None;
                }

                let mut partition = Partition {
                    pw: pw as u32,
                    ph: ph as u32,
                    tlcbgxstart: tl_prc_x_start,
                    tlcbgystart: tl_prc_y_start,
                    cbgwidthexpn: pdx,
                    cbgheightexpn: pdy,
                    cblkwidthexpn: 0,
                    cblkheightexpn: 0,
                };
                if resno != 0 {
                    partition.tlcbgxstart = int_ceildivpow2(tl_prc_x_start, 1);
                    partition.tlcbgystart = int_ceildivpow2(tl_prc_y_start, 1);
                    // Reading the COD marker has checked that these are not zero.
                    partition.cbgwidthexpn = pdx.checked_sub(1)?;
                    partition.cbgheightexpn = pdy.checked_sub(1)?;
                }
                partition.cblkwidthexpn = tccp.cblkw.min(partition.cbgwidthexpn);
                partition.cblkheightexpn = tccp.cblkh.min(partition.cbgheightexpn);

                for bandno in if resno == 0 { 0..1 } else { 1..4u32 } {
                    let step_size = stepsizes.next().copied()?;
                    let mut band = Band {
                        bandno,
                        partition,
                        ..Band::default()
                    };
                    if resno == 0 {
                        (band.x0, band.y0, band.x1, band.y1) = (res.x0, res.y0, res.x1, res.y1);
                    } else {
                        // Equation B-15 of the standard.
                        let border = |at: i32, high: u32| {
                            let offset = i64::from(high) << level_no;
                            int64_ceildivpow2(i64::from(at) - offset, level + 1)
                        };
                        band.x0 = border(tilec.x0, bandno & 1);
                        band.y0 = border(tilec.y0, bandno >> 1);
                        band.x1 = border(tilec.x1, bandno & 1);
                        band.y1 = border(tilec.y1, bandno >> 1);
                    }
                    // Table E-1: the gains of the sub-bands. The 9-7 filter of the decoder has
                    // them in its factors.
                    let log2_gain = match bandno {
                        _ if tccp.qmfbid == 0 => 0,
                        0 => 0,
                        3 => 2,
                        _ => 1,
                    };
                    // Equation E-4: the nominal dynamic range.
                    let rb = comp.prec as i32 + log2_gain;
                    // Equation E-3.
                    band.stepsize = ((1.0 + f64::from(step_size.mant) / 2048.0)
                        * 2f64.powi(rb - step_size.expn))
                        as f32;
                    // Equation E-2.
                    band.numbps = step_size.expn + tccp.numgbits as i32 - 1;
                    if !band.check_code_blocks() {
                        return None;
                    }
                    res.bands.push(band);
                }
                tilec.resolutions.push(res);
            }
            comps.push(tilec);
        }
        Some(Tile {
            comps,
            whole_tile_decoding: true,
        })
    }

    /// `opj_tcd_decode_tile`: decodes the part of the tile in the window from its packets. The
    /// samples are in the components of the tile then.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn decode(
        &mut self,
        image: &mut Image,
        cp: &CodingParameters,
        tcp: &TileCodingParameters,
        tileno: u32,
        window: Window,
        src: &[u8],
        packed: Option<&mut PackedHeaders>,
    ) -> bool {
        self.whole_tile_decoding = true;
        for (compno, tilec) in self.comps.iter_mut().enumerate() {
            let (Some(comp), Some(tccp)) = (image.comps.get(compno), tcp.tccps.get(compno)) else {
                return false;
            };
            // The intersection of the window with the tile component.
            tilec.win_x0 = (tilec.x0 as u32).max(uint_ceildiv(window.x0, comp.dx));
            tilec.win_y0 = (tilec.y0 as u32).max(uint_ceildiv(window.y0, comp.dy));
            tilec.win_x1 = (tilec.x1 as u32).min(uint_ceildiv(window.x1, comp.dx));
            tilec.win_y1 = (tilec.y1 as u32).min(uint_ceildiv(window.y1, comp.dy));
            if !is_whole_tilecomp_decoding(tilec) {
                self.whole_tile_decoding = false;
            }
            set_areas_of_interest(tilec, tccp.qmfbid);
        }

        if self.whole_tile_decoding {
            for tilec in &mut self.comps {
                let Some(res) = tilec.last_resolution() else {
                    return false;
                };
                let Some(data) = alloc_samples(res.width(), res.height()) else {
                    return false;
                };
                tilec.data = (!data.is_empty()).then_some(data);
            }
        } else {
            for tilec in &mut self.comps {
                if tilec.win_x1 < tilec.win_x0 || tilec.win_y1 < tilec.win_y0 {
                    // The caller does not decode tiles outside of the window.
                    return false;
                }
                let numresolutions = tilec.resolutions.len() as u32;
                for (resno, res) in tilec.resolutions.iter_mut().enumerate() {
                    let level = numresolutions - 1 - resno as u32;
                    res.win_x0 = uint_ceildivpow2(tilec.win_x0, level);
                    res.win_y0 = uint_ceildivpow2(tilec.win_y0, level);
                    res.win_x1 = uint_ceildivpow2(tilec.win_x1, level);
                    res.win_y1 = uint_ceildivpow2(tilec.win_y1, level);
                }
            }
        }

        // Tier 2
        if !t2::decode_packets(self, image, cp, tcp, tileno, src, packed) {
            return false;
        }

        // Tier 1
        for (tilec, tccp) in self.comps.iter_mut().zip(tcp.tccps.iter()) {
            if !t1::decode_cblks(src, tilec, tccp, self.whole_tile_decoding) {
                return false;
            }
        }

        // Now that the decoded resolution is known, the buffers of the window can be allocated.
        if !self.whole_tile_decoding {
            for (tilec, comp) in self.comps.iter_mut().zip(&image.comps) {
                let Some(res) = tilec.resolutions.get(comp.resno_decoded as usize) else {
                    return false;
                };
                let w = res.win_x1.wrapping_sub(res.win_x0);
                let h = res.win_y1.wrapping_sub(res.win_y0);
                tilec.data_win = None;
                if w > 0 && h > 0 {
                    let Some(data) = alloc_samples(w, h) else {
                        return false;
                    };
                    tilec.data_win = Some(data);
                }
            }
        }

        // The inverse wavelet transform
        for ((tilec, tccp), comp) in self
            .comps
            .iter_mut()
            .zip(tcp.tccps.iter())
            .zip(&image.comps)
        {
            let numres = comp.resno_decoded as usize + 1;
            let decoded = if tccp.qmfbid == 1 {
                dwt::decode(tilec, numres, self.whole_tile_decoding)
            } else {
                dwt::decode_real(tilec, numres, self.whole_tile_decoding)
            };
            if !decoded {
                return false;
            }
        }

        self.mct_decode(image, tcp) && self.dc_level_shift_decode(image, tcp)
    }

    /// `opj_tcd_mct_decode`: the inverse component transform.
    fn mct_decode(&mut self, image: &Image, tcp: &TileCodingParameters) -> bool {
        // With fewer than three components the C code only reports an error.
        if tcp.mct == 0 || self.comps.len() < 3 {
            return true;
        }
        let whole = self.whole_tile_decoding;
        let mut samples = 0;
        let first = self.comps[0].minimum_num_resolutions;
        for (compno, (tilec, comp)) in self.comps.iter().zip(&image.comps).take(3).enumerate() {
            if whole && tilec.minimum_num_resolutions != first {
                return false;
            }
            if comp.resno_decoded != image.comps[0].resno_decoded {
                return false;
            }
            let count = if whole {
                // Processes more than needed if a lower resolution was decoded.
                tilec
                    .last_resolution()
                    .map(|r| r.width() as usize * r.height() as usize)
            } else {
                tilec.resolutions.get(comp.resno_decoded as usize).map(|r| {
                    r.win_x1.wrapping_sub(r.win_x0) as usize
                        * r.win_y1.wrapping_sub(r.win_y0) as usize
                })
            };
            match count {
                Some(count) if compno == 0 || count == samples => samples = count,
                // Tiles don't all have the same dimension.
                _ => return false,
            }
        }
        let mut data: Vec<&mut [i32]> = Vec::with_capacity(self.comps.len());
        for tilec in &mut self.comps {
            let samples = if whole {
                &mut tilec.data
            } else {
                &mut tilec.data_win
            };
            data.push(samples.as_deref_mut().unwrap_or(&mut []));
        }
        if tcp.mct == 2 {
            let Some(matrix) = &tcp.mct_decoding_matrix else {
                return true;
            };
            // The C code does not check the components after the third one here, and reads
            // behind their data.
            if data.iter().any(|component| component.len() < samples) {
                return false;
            }
            mct::decode_custom(matrix, samples, &mut data);
        } else if let [c0, c1, c2, ..] = data.as_mut_slice() {
            if tcp.tccps.first().is_some_and(|tccp| tccp.qmfbid == 1) {
                mct::decode(c0, c1, c2);
            } else {
                mct::decode_real(c0, c1, c2);
            }
        }
        true
    }

    /// `opj_tcd_dc_level_shift_decode`: shifts the samples to their range, and clamps them.
    fn dc_level_shift_decode(&mut self, image: &Image, tcp: &TileCodingParameters) -> bool {
        for ((tilec, tccp), comp) in self
            .comps
            .iter_mut()
            .zip(tcp.tccps.iter())
            .zip(&image.comps)
        {
            let stride = tilec
                .last_resolution()
                .map_or(0, |res| res.width() as usize);
            let Some(res) = tilec.resolutions.get(comp.resno_decoded as usize) else {
                return false;
            };
            let (width, height, stride, data) = if self.whole_tile_decoding {
                (
                    res.width() as usize,
                    res.height() as usize,
                    stride,
                    &mut tilec.data,
                )
            } else {
                let width = res.win_x1.wrapping_sub(res.win_x0) as usize;
                let height = res.win_y1.wrapping_sub(res.win_y0) as usize;
                (width, height, width, &mut tilec.data_win)
            };
            if width == 0 || height == 0 {
                continue;
            }
            let Some(data) = data else {
                return false;
            };
            // The precision is from 1 to 31.
            let (min, max) = if comp.sgnd {
                (-(1i64 << (comp.prec - 1)), (1i64 << (comp.prec - 1)) - 1)
            } else {
                (0, (1i64 << comp.prec) - 1)
            };
            let (min, max) = (min as i32, max as i32);
            let shift = tccp.dc_level_shift;
            for row in data.chunks_mut(stride.max(1)).take(height) {
                let row = &mut row[..width];
                if tccp.qmfbid == 1 {
                    for value in row {
                        // Damaged data can overflow; the sum wraps.
                        *value = value.wrapping_add(shift).clamp(min, max);
                    }
                } else {
                    for value in row {
                        *value = real_sample(f32::from_bits(*value as u32), shift, min, max);
                    }
                }
            }
        }
        true
    }
}

/// Rounds a sample of the 9-7 transform to the nearest number, or to the even one of two, and
/// shifts and clamps it.
fn real_sample(value: f32, shift: i32, min: i32, max: i32) -> i32 {
    if value > i32::MAX as f32 {
        max
    } else if value < i32::MIN as f32 {
        min
    } else {
        let sum = value.round_ties_even() as i64 + i64::from(shift);
        sum.clamp(i64::from(min), i64::from(max)) as i32
    }
}

/// `opj_tcd_is_whole_tilecomp_decoding`: whether the window covers the tile component. Tolerates
/// a small margin within the reduced resolution factor.
fn is_whole_tilecomp_decoding(tilec: &TileComponent) -> bool {
    let shift = tilec.resolutions.len() as u32 - tilec.minimum_num_resolutions;
    let margin = |from: u32, to: u32| to.wrapping_sub(from).checked_shr(shift).unwrap_or(0) == 0;
    margin(tilec.x0 as u32, tilec.win_x0)
        && margin(tilec.y0 as u32, tilec.win_y0)
        && margin(tilec.win_x1, tilec.x1 as u32)
        && margin(tilec.win_y1, tilec.y1 as u32)
}

/// The part of `opj_tcd_is_subband_area_of_interest` that depends on the sub-band only: maps the
/// window to each sub-band, and adds the margin that the filters need.
fn set_areas_of_interest(tilec: &mut TileComponent, qmfbid: u32) {
    // These margins are in part the result of experimentation, says the C code.
    let filter_margin = if qmfbid == 1 { 2 } else { 3 };
    let numresolutions = tilec.resolutions.len() as u32;
    let window = [tilec.win_x0, tilec.win_y0, tilec.win_x1, tilec.win_y1];
    for (resno, res) in tilec.resolutions.iter_mut().enumerate() {
        // The number of decompositions for this resolution, table F-1.
        let nb = numresolutions - (resno as u32).max(1);
        for band in &mut res.bands {
            // Equation B-15 of the standard.
            let map = |at: u32, high: u32| {
                if nb == 0 {
                    return at;
                }
                let offset = (1 << (nb - 1)) * high;
                if at <= offset {
                    0
                } else {
                    uint_ceildivpow2(at - offset, nb)
                }
            };
            let (x0b, y0b) = (band.bandno & 1, band.bandno >> 1);
            band.interest = [
                uint_subs(map(window[0], x0b), filter_margin),
                uint_subs(map(window[1], y0b), filter_margin),
                uint_adds(map(window[2], x0b), filter_margin),
                uint_adds(map(window[3], y0b), filter_margin),
            ];
        }
    }
}

/// Whether a code-block without data is an error for the tier-1 decoder.
pub(crate) fn empty_code_block_fails(roishift: i32, style: u32) -> bool {
    if style & cblksty::HT != 0 {
        roishift != 0
    } else {
        roishift >= 31
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_to_even_and_clamps() {
        assert_eq!(real_sample(0.5, 128, 0, 255), 128);
        assert_eq!(real_sample(1.5, 128, 0, 255), 130);
        assert_eq!(real_sample(-2.5, 0, -128, 127), -2);
        assert_eq!(real_sample(3e9, 0, 0, 255), 255);
        assert_eq!(real_sample(-3e9, 0, -128, 127), -128);
        assert_eq!(real_sample(2e9, i32::MAX, 0, i32::MAX), i32::MAX);
        assert_eq!(real_sample(f32::NAN, 7, 0, 255), 7);
    }
}
