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
// Ported from PDFium: third_party/libopenjpeg/src/t2.c
// Ported from PDFium: third_party/libopenjpeg/src/t2.h

//! Tier-2: reads the packets of a tile.

use crate::bio::Bio;
use crate::image::Image;
use crate::intmath::uint_floorlog2;
use crate::j2k::{CodingParameters, TileCodingParameters, cblksty, csty};
use crate::pi::PacketIterator;
use crate::tcd::{Chunk, CodeBlock, Precinct, Segment, Tile};

/// The number of steps that the packet iterator may take after the last byte of the packet
/// headers was read. All further packets are empty, but there can be billions of them.
const MAX_STEPS_WITHOUT_DATA: u64 = 1 << 24;

/// The packet headers of the PPM or PPT markers, and how much of them was read.
#[derive(Debug, Clone, Default)]
pub(crate) struct PackedHeaders {
    pub(crate) data: Vec<u8>,
    pub(crate) pos: usize,
}

/// `opj_t2_getcommacode`.
fn comma_code(bio: &mut Bio<'_>) -> u32 {
    let mut n = 0;
    while bio.read(1) != 0 {
        n += 1;
    }
    n
}

/// `opj_t2_getnumpasses`.
fn num_passes(bio: &mut Bio<'_>) -> u32 {
    if bio.read(1) == 0 {
        return 1;
    }
    if bio.read(1) == 0 {
        return 2;
    }
    let n = bio.read(2);
    if n != 3 {
        return 3 + n;
    }
    let n = bio.read(5);
    if n != 31 {
        return 6 + n;
    }
    37 + bio.read(7)
}

/// `opj_t2_init_seg`: starts the segment `index` of a code-block.
fn init_segment(cblk: &mut CodeBlock, index: usize, style: u32, first: bool) {
    if index >= cblk.segs.len() {
        cblk.segs.resize(index + 1, Segment::default());
    }
    let maxpasses = if style & cblksty::TERMALL != 0 {
        1
    } else if style & cblksty::LAZY != 0 {
        let before = index
            .checked_sub(1)
            .and_then(|before| cblk.segs.get(before));
        match before {
            Some(before) if !first => {
                if matches!(before.maxpasses, 1 | 10) {
                    2
                } else {
                    1
                }
            }
            _ => 10,
        }
    } else {
        // See B.10.6 of the standard. 109 is probably (Mb - 1) * 3 + 1 with Mb = 37, the
        // largest number of bit planes in a sub-band.
        109
    };
    cblk.segs[index] = Segment {
        maxpasses,
        ..Segment::default()
    };
}

/// Where a packet is: `opj_pi_iterator_t` after a step.
#[derive(Clone, Copy)]
struct Packet {
    compno: usize,
    resno: usize,
    precno: u32,
    layno: u32,
}

/// The state of `opj_t2_decode_packets`.
struct Decoder<'a> {
    cp: &'a CodingParameters,
    tcp: &'a TileCodingParameters,
    /// The data of the tile, and what was read of it.
    src: &'a [u8],
    pos: usize,
}

/// `opj_t2_decode_packets`: reads all packets of the tile in `src`, and remembers which parts of
/// it belong to each code-block. `packed` has the packet headers if they are not in `src`.
/// Sets the resolution that can be decoded in each component of the image.
pub(crate) fn decode_packets(
    tile: &mut Tile,
    image: &mut Image,
    cp: &CodingParameters,
    tcp: &TileCodingParameters,
    tileno: u32,
    src: &[u8],
    mut packed: Option<&mut PackedHeaders>,
) -> bool {
    let Some(mut pi) = PacketIterator::new(image, cp, tcp, tileno) else {
        return false;
    };
    let mut decoder = Decoder {
        cp,
        tcp,
        src,
        pos: 0,
    };
    for pino in 0..pi.len() {
        // If the resolution needed is too low, one dimension of the tile component could be
        // zero. Then no packet is used to decode this resolution.
        let mut first_pass_failed = vec![true; image.comps.len()];
        if !pi.select(pino) {
            return false;
        }
        while pi.next() {
            let packet = Packet {
                compno: pi.compno as usize,
                resno: pi.resno as usize,
                precno: pi.precno,
                layno: pi.layno,
            };
            let (Some(tilec), Some(comp)) = (
                tile.comps.get(packet.compno),
                image.comps.get_mut(packet.compno),
            ) else {
                return false;
            };
            // Skips the layers and the resolutions that are not wanted, and the precincts
            // that do not intersect the area of interest.
            let skip_packet = packet.layno >= tcp.num_layers_to_decode
                || pi.resno >= tilec.minimum_num_resolutions
                || tilec.resolutions.get(packet.resno).is_none_or(|res| {
                    !res.bands
                        .iter()
                        .any(|band| band.is_of_interest(band.precinct_area(pi.precno)))
                });
            if !decoder.read_packet(tile, packet, packed.as_deref_mut(), skip_packet) {
                return false;
            }
            if !skip_packet {
                first_pass_failed[packet.compno] = false;
                comp.resno_decoded = comp.resno_decoded.max(pi.resno);
            }
            if first_pass_failed[packet.compno] && comp.resno_decoded == 0 {
                let minimum = tile.comps[packet.compno].minimum_num_resolutions;
                comp.resno_decoded = minimum.saturating_sub(1);
            }
            let left = match &packed {
                Some(headers) => headers.data.len() - headers.pos,
                None => src.len() - decoder.pos,
            };
            if left == 0 {
                pi.limit_steps(MAX_STEPS_WITHOUT_DATA);
            }
        }
        if pi.gave_up() {
            // Only empty packets are left. They would still count for the resolutions.
            for (compno, resno1) in pi.remaining(pino) {
                let comp = &mut image.comps[compno as usize];
                let minimum = tile.comps[compno as usize].minimum_num_resolutions;
                let resno = resno1.min(minimum).saturating_sub(1);
                comp.resno_decoded = comp.resno_decoded.max(resno);
            }
            break;
        }
    }
    true
}

impl Decoder<'_> {
    /// `opj_t2_decode_packet` and `opj_t2_skip_packet`.
    fn read_packet(
        &mut self,
        tile: &mut Tile,
        packet: Packet,
        packed: Option<&mut PackedHeaders>,
        skip: bool,
    ) -> bool {
        match self.read_packet_header(tile, packet, packed) {
            None => false,
            Some(false) => true,
            Some(true) if skip => self.skip_packet_data(tile, packet),
            Some(true) => self.read_packet_data(tile, packet),
        }
    }

    /// The precincts of the packet in the sub-bands that are not empty.
    fn precincts(tile: &mut Tile, packet: Packet) -> impl Iterator<Item = Option<&mut Precinct>> {
        tile.comps
            .get_mut(packet.compno)
            .and_then(|tilec| tilec.resolutions.get_mut(packet.resno))
            .into_iter()
            .flat_map(|res| &mut res.bands)
            .filter(|band| !band.is_empty())
            .map(move |band| band.precinct_mut(packet.precno))
    }

    /// `opj_t2_read_packet_header`: whether the packet has data, or none for wrong data.
    fn read_packet_header(
        &mut self,
        tile: &mut Tile,
        packet: Packet,
        packed: Option<&mut PackedHeaders>,
    ) -> Option<bool> {
        let res = tile
            .comps
            .get_mut(packet.compno)?
            .resolutions
            .get_mut(packet.resno)?;
        if packet.layno == 0 {
            for band in res.bands.iter_mut().filter(|band| !band.is_empty()) {
                if packet.precno >= band.precinct_count() {
                    return None;
                }
                // A precinct that does not exist yet starts like this.
                if let Some(precinct) = band.precincts.get_mut(&packet.precno) {
                    precinct.reset();
                }
            }
        }

        // SOP markers are optional.
        let rest = self.src.get(self.pos..)?;
        if self.tcp.csty & csty::SOP != 0 && rest.len() >= 6 && rest.starts_with(&[0xff, 0x91]) {
            self.pos += 6;
        }

        // The header is in the PPM or PPT markers, or in front of the data.
        let (header, header_pos) = match packed {
            Some(packed) => (packed.data.as_slice(), &mut packed.pos),
            None => (self.src, &mut self.pos),
        };
        let header = header.get(*header_pos..)?;
        let mut bio = Bio::new(header);
        let present = bio.read(1) != 0;
        if present {
            let tccp = self.tcp.tccps.get(packet.compno)?;
            for band in res.bands.iter_mut().filter(|band| !band.is_empty()) {
                let numbps = band.numbps;
                let precinct = band.precinct_mut(packet.precno)?;
                read_code_block_headers(&mut bio, precinct, packet.layno, numbps, tccp.cblksty)?;
            }
        }
        // The C code ignores a missing byte when the packet is empty.
        if !bio.inalign() && present {
            return None;
        }
        let mut length = bio.numbytes();
        // EPH markers are required.
        if self.tcp.csty & csty::EPH != 0 {
            if !header.get(length..)?.starts_with(&[0xff, 0x92]) {
                return None;
            }
            length += 2;
        }
        if present && length == 0 {
            return None;
        }
        *header_pos += length;
        Some(present)
    }

    /// `opj_t2_read_packet_data`: gives the data of the packet to the code-blocks.
    fn read_packet_data(&mut self, tile: &mut Tile, packet: Packet) -> bool {
        let strict = self.cp.strict;
        let mut partial_buffer = false;
        for precinct in Self::precincts(tile, packet) {
            let Some(precinct) = precinct else {
                return false;
            };
            for cblk in precinct.cblks.iter_mut().flatten() {
                if cblk.numnewpasses == 0 {
                    continue;
                }
                if partial_buffer || cblk.corrupted {
                    // If a previous segment in this packet could not be decoded, or if this
                    // code-block was corrupted in a previous layer.
                    cblk.chunks.clear();
                    cblk.corrupted = true;
                    continue;
                }
                let mut index = current_segment(cblk);
                loop {
                    let Some(seg) = cblk.segs.get_mut(index) else {
                        return false;
                    };
                    let length = seg.newlen as usize;
                    if length > self.src.len() - self.pos {
                        if strict {
                            return false;
                        }
                        // Skips this code-block and the following ones in this packet.
                        partial_buffer = true;
                        cblk.corrupted = true;
                        cblk.chunks.clear();
                        break;
                    }
                    cblk.chunks.push(Chunk {
                        offset: self.pos,
                        len: length,
                    });
                    self.pos += length;
                    // The lengths add up to at most the size of the data.
                    seg.len = seg.len.wrapping_add(seg.newlen);
                    seg.numpasses = seg.numpasses.wrapping_add(seg.numnewpasses);
                    seg.real_num_passes = seg.numpasses;
                    let Some(left) = cblk.numnewpasses.checked_sub(seg.numnewpasses) else {
                        return false;
                    };
                    cblk.numnewpasses = left;
                    if left == 0 {
                        break;
                    }
                    index += 1;
                    cblk.numsegs += 1;
                }
                cblk.real_num_segs = cblk.numsegs;
            }
        }
        if partial_buffer {
            self.pos = self.src.len();
        }
        true
    }

    /// `opj_t2_skip_packet_data`.
    fn skip_packet_data(&mut self, tile: &mut Tile, packet: Packet) -> bool {
        for precinct in Self::precincts(tile, packet) {
            let Some(precinct) = precinct else {
                return false;
            };
            for cblk in precinct.cblks.iter_mut().flatten() {
                if cblk.numnewpasses == 0 {
                    continue;
                }
                let mut index = current_segment(cblk);
                loop {
                    let Some(seg) = cblk.segs.get_mut(index) else {
                        return false;
                    };
                    let length = seg.newlen as usize;
                    if length > self.src.len() - self.pos {
                        if self.cp.strict {
                            return false;
                        }
                        self.pos = self.src.len();
                        return true;
                    }
                    self.pos += length;
                    seg.numpasses = seg.numpasses.wrapping_add(seg.numnewpasses);
                    let Some(left) = cblk.numnewpasses.checked_sub(seg.numnewpasses) else {
                        return false;
                    };
                    cblk.numnewpasses = left;
                    if left == 0 {
                        break;
                    }
                    index += 1;
                    cblk.numsegs += 1;
                }
            }
        }
        true
    }
}

/// The segment that the next passes of a code-block belong to. Counts it if it is a new one.
fn current_segment(cblk: &mut CodeBlock) -> usize {
    let last = cblk.numsegs.checked_sub(1);
    match last.and_then(|last| cblk.segs.get(last as usize)) {
        Some(seg) if seg.numpasses != seg.maxpasses => cblk.numsegs as usize - 1,
        _ => {
            cblk.numsegs += 1;
            cblk.numsegs as usize - 1
        }
    }
}

/// The part of `opj_t2_read_packet_header` for the code-blocks of a precinct: which of them the
/// packet has data for, with how many passes and bytes. None for wrong data.
fn read_code_block_headers(
    bio: &mut Bio<'_>,
    precinct: &mut Precinct,
    layno: u32,
    band_numbps: i32,
    style: u32,
) -> Option<()> {
    for cblkno in 0..precinct.cblks.len() {
        let known = precinct.cblks[cblkno]
            .as_ref()
            .is_some_and(|cblk| cblk.numsegs != 0);
        let included = if known {
            bio.read(1) != 0
        } else {
            // Not yet included: the inclusion tag tree.
            precinct
                .incltree
                .as_mut()?
                .decode(bio, cblkno as u32, layno as i32 + 1)
        };
        if !included {
            if let Some(cblk) = &mut precinct.cblks[cblkno] {
                cblk.numnewpasses = 0;
            }
            continue;
        }
        let zero_planes = if known {
            0
        } else {
            // The tag tree of the zero bit planes. Its values are at most 999.
            let tree = precinct.imsbtree.as_mut()?;
            (0..).find(|&i| tree.decode(bio, cblkno as u32, i))?
        };
        let cblk = precinct.code_block_mut(cblkno)?;
        if !known {
            cblk.mb = band_numbps as u32;
            // Wraps for more zero bit planes than there are, as in the C code.
            cblk.numbps = (band_numbps as u32)
                .wrapping_add(1)
                .wrapping_sub(zero_planes as u32);
            cblk.numlenbits = 3;
        }
        cblk.numnewpasses = num_passes(bio);
        cblk.numlenbits = cblk.numlenbits.saturating_add(comma_code(bio));
        let mut segno = 0;
        if !known {
            init_segment(cblk, segno, style, true);
        } else {
            segno = cblk.numsegs as usize - 1;
            let seg = cblk.segs.get(segno)?;
            if seg.numpasses == seg.maxpasses {
                segno += 1;
                init_segment(cblk, segno, style, false);
            }
        }
        let mut n = cblk.numnewpasses as i32;
        loop {
            let seg = cblk.segs.get_mut(segno)?;
            seg.numnewpasses = if style & cblksty::HT != 0 {
                if segno == 0 { 1 } else { n as u32 }
            } else {
                (seg.maxpasses.wrapping_sub(seg.numpasses) as i32).min(n) as u32
            };
            let bit_number = cblk
                .numlenbits
                .saturating_add(uint_floorlog2(seg.numnewpasses));
            if bit_number > 32 {
                return None;
            }
            seg.newlen = bio.read(bit_number);
            n = n.wrapping_sub(seg.numnewpasses as i32);
            if n <= 0 {
                break;
            }
            segno += 1;
            init_segment(cblk, segno, style, false);
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_number_of_passes() {
        let read = |bytes: &[u8]| num_passes(&mut Bio::new(bytes));
        assert_eq!(read(&[0b0000_0000]), 1);
        assert_eq!(read(&[0b1000_0000]), 2);
        assert_eq!(read(&[0b1101_0000]), 4);
        assert_eq!(read(&[0b1111_0000, 0b1000_0000]), 7);
        assert_eq!(read(&[0b1111_1111, 0b0111_1111, 0b1000_0000]), 164);
    }

    #[test]
    fn lazy_segments_have_changing_lengths() {
        let mut cblk = CodeBlock::default();
        init_segment(&mut cblk, 0, cblksty::LAZY, true);
        for index in 1..5 {
            init_segment(&mut cblk, index, cblksty::LAZY, false);
        }
        let passes: Vec<u32> = cblk.segs.iter().map(|seg| seg.maxpasses).collect();
        assert_eq!(passes, [10, 2, 1, 2, 1]);
    }
}
