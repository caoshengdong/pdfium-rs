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
// Copyright (c) 2008, Jerome Fimes, Communications & Systemes <jerome.fimes@c-s.fr>
// Copyright (c) 2006-2007, Parvatha Elangovan
// Copyright (c) 2010-2011, Kaori Hagihara
// Copyright (c) 2011-2012, Centre National d'Etudes Spatiales (CNES), France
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
// Ported from PDFium: third_party/libopenjpeg/src/j2k.c
// Ported from PDFium: third_party/libopenjpeg/src/j2k.h

//! The codestream: its markers, and the decoding of its tiles.
//!
//! Left out, compared with the C file: encoding, the index and the information structures for
//! callers, the choice of single tiles and components, and the messages.

use std::sync::Arc;

use crate::cio::{Stream, read_bytes};
use crate::image::{Image, ImageComponent, alloc_samples};
use crate::intmath::{int_ceildiv, int_ceildivpow2, uint_adds, uint_ceildiv, uint_ceildivpow2};
use crate::t2::PackedHeaders;
use crate::tcd::{Tile, TileComponent, Window};

/// `OPJ_J2K_MAXRLVLS`: the largest number of resolutions.
const MAX_RESOLUTIONS: usize = 33;
/// `OPJ_J2K_MAXBANDS`.
const MAX_BANDS: usize = 3 * MAX_RESOLUTIONS - 2;
/// `J2K_MAX_POCS`.
const MAX_POCS: usize = 32;
/// `OPJ_COMMON_CBLK_DATA_EXTRA`.
const COMMON_CBLK_DATA_EXTRA: u32 = 2;

/// `J2K_CP_CSTY_*`: the coding styles of a tile.
pub(crate) mod csty {
    /// Precinct sizes are given.
    pub(crate) const PRT: u32 = 1;
    /// There are SOP markers.
    pub(crate) const SOP: u32 = 2;
    /// There are EPH markers.
    pub(crate) const EPH: u32 = 4;
}

/// `J2K_CCP_CBLKSTY_*`: the styles of the code-blocks.
pub(crate) mod cblksty {
    /// Selective arithmetic coding bypass.
    pub(crate) const LAZY: u32 = 0x01;
    /// Resets the context probabilities at coding pass boundaries.
    pub(crate) const RESET: u32 = 0x02;
    /// Termination on each coding pass.
    pub(crate) const TERMALL: u32 = 0x04;
    /// Vertically stripe causal context.
    pub(crate) const VSC: u32 = 0x08;
    // 0x10 is predictable termination, which needs nothing from a decoder.
    /// Segmentation symbols.
    pub(crate) const SEGSYM: u32 = 0x20;
    /// High throughput code-blocks only.
    pub(crate) const HT: u32 = 0x40;
    /// High throughput and other code-blocks. Not supported.
    pub(crate) const HTMIXED: u32 = 0x80;
}

/// `J2K_CCP_QNTSTY_*`: the quantization styles.
mod qntsty {
    pub(super) const NOQNT: u32 = 0;
    pub(super) const SIQNT: u32 = 1;
}

/// `J2K_MS_*`: the markers.
mod marker {
    pub(super) const SOC: u32 = 0xff4f;
    pub(super) const CAP: u32 = 0xff50;
    pub(super) const SIZ: u32 = 0xff51;
    pub(super) const COD: u32 = 0xff52;
    pub(super) const COC: u32 = 0xff53;
    pub(super) const TLM: u32 = 0xff55;
    pub(super) const PLM: u32 = 0xff57;
    pub(super) const PLT: u32 = 0xff58;
    pub(super) const CPF: u32 = 0xff59;
    pub(super) const QCD: u32 = 0xff5c;
    pub(super) const QCC: u32 = 0xff5d;
    pub(super) const RGN: u32 = 0xff5e;
    pub(super) const POC: u32 = 0xff5f;
    pub(super) const PPM: u32 = 0xff60;
    pub(super) const PPT: u32 = 0xff61;
    pub(super) const CRG: u32 = 0xff63;
    pub(super) const COM: u32 = 0xff64;
    pub(super) const MCT: u32 = 0xff74;
    pub(super) const MCC: u32 = 0xff75;
    pub(super) const MCO: u32 = 0xff77;
    pub(super) const CBD: u32 = 0xff78;
    pub(super) const SOT: u32 = 0xff90;
    pub(super) const SOP: u32 = 0xff91;
    pub(super) const SOD: u32 = 0xff93;
    pub(super) const EOC: u32 = 0xffd9;
}

/// `J2K_STATUS`: what the decoder expects next, as bits.
mod state {
    pub(super) const NONE: u32 = 0;
    /// The SIZ marker.
    pub(super) const MHSIZ: u32 = 0x0002;
    /// The main header.
    pub(super) const MH: u32 = 0x0004;
    /// The SOT marker of a tile-part.
    pub(super) const TPHSOT: u32 = 0x0008;
    /// The header of a tile-part.
    pub(super) const TPH: u32 = 0x0010;
    /// There is no EOC marker at the end.
    pub(super) const NEOC: u32 = 0x0040;
    /// The data of a tile was read.
    pub(super) const DATA: u32 = 0x0080;
    pub(super) const EOC: u32 = 0x0100;
}

/// `OPJ_PROG_ORDER`: the order of the packets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ProgressionOrder {
    #[default]
    Lrcp,
    Rlcp,
    Rpcl,
    Pcrl,
    Cprl,
    /// `OPJ_PROG_UNKNOWN`: a wrong order in a COD marker, which makes the tile fail.
    Unknown,
    /// A wrong order in a POC marker, which the C code keeps as a number. It has no packets.
    Invalid,
}

impl From<u32> for ProgressionOrder {
    fn from(value: u32) -> ProgressionOrder {
        match value {
            0 => ProgressionOrder::Lrcp,
            1 => ProgressionOrder::Rlcp,
            2 => ProgressionOrder::Rpcl,
            3 => ProgressionOrder::Pcrl,
            4 => ProgressionOrder::Cprl,
            _ => ProgressionOrder::Invalid,
        }
    }
}

/// `opj_poc_t`: a progression order change.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Poc {
    pub(crate) resno0: u32,
    pub(crate) compno0: u32,
    pub(crate) layno1: u32,
    pub(crate) resno1: u32,
    pub(crate) compno1: u32,
    pub(crate) order: ProgressionOrder,
}

/// `opj_stepsize_t`: the quantization step size of a sub-band.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct StepSize {
    pub(crate) expn: i32,
    pub(crate) mant: u32,
}

/// `opj_tccp_t`: the coding parameters of a component of a tile.
#[derive(Debug, Clone)]
pub(crate) struct ComponentCodingParameters {
    pub(crate) csty: u32,
    pub(crate) numresolutions: u32,
    /// The exponents of the size of the code-blocks.
    pub(crate) cblkw: u32,
    pub(crate) cblkh: u32,
    pub(crate) cblksty: u32,
    /// 1 for the reversible 5-3 transform, 0 for the 9-7 transform.
    pub(crate) qmfbid: u32,
    qntsty: u32,
    pub(crate) stepsizes: [StepSize; MAX_BANDS],
    pub(crate) numgbits: u32,
    /// The shift of the region of interest.
    pub(crate) roishift: i32,
    /// The exponents of the precinct sizes.
    pub(crate) prcw: [u32; MAX_RESOLUTIONS],
    pub(crate) prch: [u32; MAX_RESOLUTIONS],
    pub(crate) dc_level_shift: i32,
}

impl Default for ComponentCodingParameters {
    fn default() -> ComponentCodingParameters {
        ComponentCodingParameters {
            csty: 0,
            numresolutions: 0,
            cblkw: 0,
            cblkh: 0,
            cblksty: 0,
            qmfbid: 0,
            qntsty: 0,
            stepsizes: [StepSize::default(); MAX_BANDS],
            numgbits: 0,
            roishift: 0,
            prcw: [0; MAX_RESOLUTIONS],
            prch: [0; MAX_RESOLUTIONS],
            dc_level_shift: 0,
        }
    }
}

/// `J2K_MCT_ELEMENT_TYPE`: the type of the numbers in an MCT marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum MctElementType {
    #[default]
    Int16,
    Int32,
    Float,
    Double,
}

impl MctElementType {
    /// `MCT_ELEMENT_SIZE`.
    fn size(self) -> usize {
        match self {
            MctElementType::Int16 => 2,
            MctElementType::Int32 | MctElementType::Float => 4,
            MctElementType::Double => 8,
        }
    }
}

/// `opj_mct_data_t`: an array from an MCT marker.
#[derive(Debug, Clone, Default)]
struct MctRecord {
    element_type: MctElementType,
    index: u32,
    data: Option<Arc<[u8]>>,
}

impl MctRecord {
    /// The array, if it has `count` elements.
    fn elements(&self, count: usize) -> Option<impl Iterator<Item = MctElement> + '_> {
        let size = self.element_type.size();
        let data = self
            .data
            .as_deref()
            .filter(|data| data.len() == size * count)?;
        let element_type = self.element_type;
        Some(data.chunks_exact(size).map(move |bytes| {
            let low = read_bytes(bytes, 0, size.min(4));
            match element_type {
                // The C code takes the bytes as numbers without sign.
                MctElementType::Int16 | MctElementType::Int32 => MctElement::Int(low),
                MctElementType::Float => MctElement::Float(f64::from(f32::from_bits(low))),
                MctElementType::Double => {
                    let bits = u64::from(low) << 32 | u64::from(read_bytes(bytes, 4, 4));
                    MctElement::Float(f64::from_bits(bits))
                }
            }
        }))
    }
}

/// A number from an MCT marker.
enum MctElement {
    Int(u32),
    Float(f64),
}

impl MctElement {
    /// `j2k_mct_read_functions_to_float`.
    fn to_float(&self) -> f32 {
        match *self {
            MctElement::Int(value) => value as f32,
            MctElement::Float(value) => value as f32,
        }
    }

    /// `j2k_mct_read_functions_to_int32`.
    fn to_int(&self) -> i32 {
        match *self {
            MctElement::Int(value) => value as i32,
            MctElement::Float(value) => value as i32,
        }
    }
}

/// `opj_simple_mcc_decorrelation_data_t`: a collection from an MCC marker. The arrays are
/// indices of MCT records.
#[derive(Debug, Clone, Default)]
struct MccRecord {
    index: u32,
    nb_comps: u32,
    decorrelation_array: Option<usize>,
    offset_array: Option<usize>,
}

/// The records of a tile for the custom component transform. A marker can end after it changed
/// the record behind the last one; the next marker takes over what is in it.
#[derive(Debug, Clone, Default)]
struct MctRecords {
    mct: Vec<MctRecord>,
    nb_mct: usize,
    mcc: Vec<MccRecord>,
    nb_mcc: usize,
}

/// `opj_tcp_t`: the coding parameters of a tile, and its data.
#[derive(Debug, Clone, Default)]
pub(crate) struct TileCodingParameters {
    pub(crate) csty: u32,
    pub(crate) order: ProgressionOrder,
    pub(crate) numlayers: u32,
    pub(crate) num_layers_to_decode: u32,
    /// 0 for none, 1 for the transforms of part 1, 2 for a custom one.
    pub(crate) mct: u32,
    /// The number of progression order changes, less one.
    pub(crate) numpocs: u32,
    pub(crate) pocs: Vec<Poc>,
    /// Whether there are progression order changes.
    pub(crate) poc: bool,
    /// The coding parameters of the components, shared until a tile changes them.
    pub(crate) tccps: Arc<Vec<ComponentCodingParameters>>,
    /// The packed packet headers of PPT markers, by their numbers.
    ppt: bool,
    ppt_markers: Vec<Option<Vec<u8>>>,
    ppt_data: Option<PackedHeaders>,
    /// The number of the last tile-part that was read, or -1.
    current_tile_part_number: i32,
    nb_tile_parts: u32,
    /// The data of the tile-parts.
    data: Option<Vec<u8>>,
    /// The matrix of the custom component transform.
    pub(crate) mct_decoding_matrix: Option<Arc<[f32]>>,
    records: Arc<MctRecords>,
}

/// `opj_cp_t`: the coding parameters.
#[derive(Debug, Default)]
pub(crate) struct CodingParameters {
    /// The origin of the tile grid, and the size of the tiles.
    pub(crate) tx0: u32,
    pub(crate) ty0: u32,
    pub(crate) tdx: u32,
    pub(crate) tdy: u32,
    /// The number of tiles in a row and in a column.
    pub(crate) tw: u32,
    pub(crate) th: u32,
    /// The number of the highest resolutions to leave out.
    pub(crate) reduce: u32,
    /// The number of layers to decode, or 0 for all.
    layer: u32,
    /// Whether damaged files are errors.
    pub(crate) strict: bool,
    /// The packed packet headers of PPM markers, by their numbers.
    ppm: bool,
    ppm_markers: Vec<Option<Vec<u8>>>,
    ppm_data: PackedHeaders,
}

/// `opj_j2k_tlm_info_t`: the tile-parts that TLM markers list.
#[derive(Debug, Default)]
struct Tlm {
    invalid: bool,
    /// The tile and the length of each tile-part.
    entries: Vec<(u32, u32)>,
    /// The start and the end of the tile-parts of each tile. The C code has them in its index
    /// of the codestream.
    tile_parts: Vec<Vec<(u64, u64)>>,
}

/// `opj_j2k_t`: the decoder of a codestream.
#[derive(Debug)]
pub(crate) struct J2k {
    pub(crate) cp: CodingParameters,
    default_tcp: TileCodingParameters,
    /// The parameters of the tiles. A tile gets the default ones when it is seen first.
    tcps: Vec<Option<Box<TileCodingParameters>>>,
    private_image: Option<Image>,
    output_image: Image,
    /// The tile that is decoded.
    tile: Tile,
    /// The components where the C code still has the samples of an earlier tile. It treats
    /// them as the samples of a component that is empty in the current tile.
    has_old_data: Vec<bool>,
    /// The size in the IHDR box of a JP2 file, or 0.
    pub(crate) ihdr_w: u32,
    pub(crate) ihdr_h: u32,
    state: u32,
    current_tile_number: u32,
    sot_length: u32,
    start_tile_x: u32,
    start_tile_y: u32,
    end_tile_x: u32,
    end_tile_y: u32,
    /// Whether all tile-parts of the current tile were read.
    can_decode: bool,
    last_tile_part: bool,
    skip_data: bool,
    nb_tile_parts_correction_checked: bool,
    nb_tile_parts_correction: u32,
    tlm: Tlm,
    /// The positions of the tile-parts that the area to decode needs, and the next of them.
    intersecting_tile_parts: Vec<u64>,
    idx_intersecting_tile_parts: usize,
}

/// `opj_j2k_get_marker_handler`: the states in which a marker can appear, or none if it is not
/// known.
fn marker_states(id: u32) -> Option<u32> {
    use marker::*;
    match id {
        SOT => Some(state::MH | state::TPHSOT),
        COD | COC | RGN | QCD | QCC | POC | COM | MCT | MCC | MCO => Some(state::MH | state::TPH),
        SIZ => Some(state::MHSIZ),
        TLM | PLM | PPM | CRG | CBD | CAP | CPF => Some(state::MH),
        PLT | PPT => Some(state::TPH),
        SOP => Some(state::NONE),
        _ => None,
    }
}

/// `opj_j2k_get_sot_values`: the tile, the length, the tile-part and the number of tile-parts.
fn sot_values(data: &[u8]) -> Option<[u32; 4]> {
    let fields = [(0, 2), (2, 4), (6, 1), (7, 1)];
    (data.len() == 8).then(|| fields.map(|(at, size)| read_bytes(data, at, size)))
}

/// Puts a marker with packed packet headers into the list. None if its number was there before.
fn add_packed_headers(markers: &mut Vec<Option<Vec<u8>>>, data: &[u8]) -> Option<()> {
    let (number, data) = data.split_first()?;
    let number = usize::from(*number);
    if markers.len() <= number {
        markers.resize(number + 1, None);
    }
    if markers[number].is_some() {
        return None;
    }
    markers[number] = Some(data.to_vec());
    Some(())
}

/// A reader of the fields of a marker segment.
struct Fields<'a> {
    data: &'a [u8],
}

impl Fields<'_> {
    /// The callers have checked the size.
    fn take(&mut self, size: usize) -> u32 {
        let value = read_bytes(self.data, 0, size);
        self.data = self.data.get(size..).unwrap_or(&[]);
        value
    }

    fn len(&self) -> usize {
        self.data.len()
    }
}

impl J2k {
    /// `opj_j2k_create_decompress` and `opj_j2k_setup_decoder`.
    pub(crate) fn new(reduce: u32, layer: u32) -> J2k {
        J2k {
            // The strict mode is the default, but the number of the tile-parts is checked then.
            cp: CodingParameters {
                reduce,
                layer,
                strict: true,
                ..CodingParameters::default()
            },
            default_tcp: TileCodingParameters {
                current_tile_part_number: -1,
                ..TileCodingParameters::default()
            },
            tcps: Vec::new(),
            private_image: None,
            output_image: Image::default(),
            tile: Tile::default(),
            has_old_data: Vec::new(),
            ihdr_w: 0,
            ihdr_h: 0,
            state: state::NONE,
            current_tile_number: 0,
            sot_length: 0,
            start_tile_x: 0,
            start_tile_y: 0,
            end_tile_x: 0,
            end_tile_y: 0,
            can_decode: false,
            last_tile_part: false,
            skip_data: false,
            nb_tile_parts_correction_checked: false,
            nb_tile_parts_correction: 0,
            tlm: Tlm::default(),
            intersecting_tile_parts: Vec::new(),
            idx_intersecting_tile_parts: 0,
        }
    }

    /// `opj_j2k_decoder_set_strict_mode`.
    pub(crate) fn set_strict_mode(&mut self, strict: bool) {
        self.cp.strict = strict;
        if strict {
            self.nb_tile_parts_correction_checked = true;
        }
    }

    fn numcomps(&self) -> usize {
        self.private_image
            .as_ref()
            .map_or(0, |image| image.comps.len())
    }

    fn nb_tiles(&self) -> u32 {
        // Checked by the SIZ marker.
        self.cp.tw * self.cp.th
    }

    /// The parameters of a tile that was seen before.
    fn existing_tcp(&self, tileno: u32) -> Option<&TileCodingParameters> {
        self.tcps.get(tileno as usize)?.as_deref()
    }

    /// The parameters of a tile. `opj_j2k_copy_default_tcp_and_create_tcd` makes the copies for
    /// all tiles in advance.
    fn tile_tcp(&mut self, tileno: u32) -> Option<&mut TileCodingParameters> {
        let default = &self.default_tcp;
        let entry = self.tcps.get_mut(tileno as usize)?;
        Some(entry.get_or_insert_with(|| {
            Box::new(TileCodingParameters {
                current_tile_part_number: -1,
                ..default.clone()
            })
        }))
    }

    /// The parameters that a marker changes: those of the tile in the header of a tile-part,
    /// otherwise the default ones.
    fn current_tcp(&mut self) -> Option<&mut TileCodingParameters> {
        if self.state == state::TPH {
            self.tile_tcp(self.current_tile_number)
        } else {
            Some(&mut self.default_tcp)
        }
    }

    /// `opj_j2k_read_header`: reads the main header.
    pub(crate) fn read_header(&mut self, stream: &mut Stream<'_>) -> Option<Image> {
        self.private_image = Some(Image::default());
        if self.state != state::NONE || self.read_header_procedure(stream).is_none() {
            self.private_image = None;
            return None;
        }
        self.private_image.as_ref().map(Image::copy_header)
    }

    /// `opj_j2k_read_header_procedure`.
    fn read_header_procedure(&mut self, stream: &mut Stream<'_>) -> Option<()> {
        // opj_j2k_read_soc
        if stream.read_u16()? != marker::SOC {
            return None;
        }
        self.state = state::MHSIZ;

        let (mut has_siz, mut has_cod, mut has_qcd) = (false, false, false);
        let mut current_marker = stream.read_u16()?;
        while current_marker != marker::SOT {
            if current_marker < 0xff00 {
                return None;
            }
            let states = match marker_states(current_marker) {
                Some(states) => states,
                None => {
                    current_marker = self.read_unk(stream)?;
                    if current_marker == marker::SOT {
                        break;
                    }
                    marker_states(current_marker)?
                }
            };
            has_siz |= current_marker == marker::SIZ;
            has_cod |= current_marker == marker::COD;
            has_qcd |= current_marker == marker::QCD;
            if self.state & states == 0 {
                return None;
            }
            let size = stream.read_u16()?.checked_sub(2)?;
            let data = stream.read(size as usize)?;
            self.read_marker(current_marker, data)?;
            current_marker = stream.read_u16()?;
        }
        if !(has_siz && has_cod && has_qcd) {
            return None;
        }
        self.merge_ppm()?;
        self.build_tp_index_from_tlm(stream.tell() as u64 - 2);
        self.state = state::TPHSOT;
        Some(())
    }

    /// `opj_j2k_read_unk`: skips an unknown marker, and returns the next one that is known.
    fn read_unk(&mut self, stream: &mut Stream<'_>) -> Option<u32> {
        loop {
            let unknown_marker = stream.read_u16()?;
            if unknown_marker < 0xff00 {
                continue;
            }
            let states = marker_states(unknown_marker);
            if self.state & states.unwrap_or(state::MH | state::TPH) == 0 {
                return None;
            }
            if states.is_some() {
                return Some(unknown_marker);
            }
        }
    }

    /// The handlers of `j2k_memory_marker_handler_tab`.
    fn read_marker(&mut self, id: u32, data: &[u8]) -> Option<()> {
        match id {
            marker::SOT => self.read_sot(data),
            marker::COD => self.read_cod(data),
            marker::COC => self.read_coc(data),
            marker::RGN => self.read_rgn(data),
            marker::QCD => self.read_qcd(data),
            marker::QCC => self.read_qcc(data),
            marker::POC => self.read_poc(data),
            marker::SIZ => self.read_siz(data),
            marker::TLM => self.read_tlm(data),
            marker::PLM => (!data.is_empty()).then_some(()),
            marker::PLT => Self::read_plt(data),
            marker::PPM => self.read_ppm(data),
            marker::PPT => self.read_ppt(data),
            marker::CRG => (data.len() == self.numcomps() * 4).then_some(()),
            marker::MCT => self.read_mct(data),
            marker::CBD => self.read_cbd(data),
            marker::MCC => self.read_mcc(data),
            marker::MCO => self.read_mco(data),
            marker::COM | marker::CAP | marker::CPF => Some(()),
            _ => None,
        }
    }

    /// `opj_j2k_read_siz`: the sizes of the image and of the tiles.
    fn read_siz(&mut self, data: &[u8]) -> Option<()> {
        let nb_comp = data.len().checked_sub(36)? / 3;
        if !data.len().is_multiple_of(3) {
            return None;
        }
        let image = self.private_image.as_mut()?;
        let cp = &mut self.cp;
        let mut fields = Fields { data };
        fields.take(2); // Rsiz (capabilities)
        image.x1 = fields.take(4);
        image.y1 = fields.take(4);
        image.x0 = fields.take(4);
        image.y0 = fields.take(4);
        cp.tdx = fields.take(4);
        cp.tdy = fields.take(4);
        cp.tx0 = fields.take(4);
        cp.ty0 = fields.take(4);
        let numcomps = fields.take(2) as usize;
        if numcomps >= 16385 || numcomps != nb_comp {
            return None;
        }
        // Negative or empty image size
        if image.x0 >= image.x1 || image.y0 >= image.y1 {
            return None;
        }
        if cp.tdx == 0 || cp.tdy == 0 {
            return None;
        }
        // Illegal tile offset
        if cp.tx0 > image.x0
            || cp.ty0 > image.y0
            || uint_adds(cp.tx0, cp.tdx) <= image.x0
            || uint_adds(cp.ty0, cp.tdy) <= image.y0
        {
            return None;
        }
        let size = (image.x1 - image.x0, image.y1 - image.y0);
        if self.ihdr_w > 0 && self.ihdr_h > 0 && (self.ihdr_w, self.ihdr_h) != size {
            return None;
        }

        for _ in 0..numcomps {
            let depth = fields.take(1);
            let comp = ImageComponent {
                prec: (depth & 0x7f) + 1,
                sgnd: depth >> 7 != 0,
                dx: fields.take(1),
                dy: fields.take(1),
                factor: cp.reduce,
                ..ImageComponent::default()
            };
            // The standard allows 38 bits, the library 31.
            if comp.dx < 1 || comp.dy < 1 || comp.prec > 31 {
                return None;
            }
            image.comps.push(comp);
        }

        cp.tw = uint_ceildiv(image.x1 - cp.tx0, cp.tdx);
        cp.th = uint_ceildiv(image.y1 - cp.ty0, cp.tdy);
        if cp.tw == 0 || cp.th == 0 || cp.tw > 65535 / cp.th {
            return None;
        }
        // The tiles to decode
        (self.start_tile_x, self.start_tile_y) = (0, 0);
        (self.end_tile_x, self.end_tile_y) = (cp.tw, cp.th);

        self.tcps.resize_with((cp.tw * cp.th) as usize, || None);
        let tccps = image.comps.iter().map(|comp| ComponentCodingParameters {
            dc_level_shift: if comp.sgnd { 0 } else { 1 << (comp.prec - 1) },
            ..ComponentCodingParameters::default()
        });
        self.default_tcp.tccps = Arc::new(tccps.collect());
        self.state = state::MH;
        image.update_component_headers(&self.cp);
        Some(())
    }

    /// `opj_j2k_read_cod`: the coding style of a tile.
    fn read_cod(&mut self, data: &[u8]) -> Option<()> {
        let (reduce, layer) = (self.cp.reduce, self.cp.layer);
        let tcp = self.current_tcp()?;
        if data.len() < 5 {
            return None;
        }
        let mut fields = Fields { data };
        tcp.csty = fields.take(1);
        if tcp.csty & !(csty::PRT | csty::SOP | csty::EPH) != 0 {
            return None;
        }
        // An order that is not known is an error only when the packets are read.
        tcp.order = match ProgressionOrder::from(fields.take(1)) {
            ProgressionOrder::Invalid => ProgressionOrder::Unknown,
            order => order,
        };
        tcp.numlayers = fields.take(2);
        if tcp.numlayers < 1 {
            return None;
        }
        tcp.num_layers_to_decode = if layer != 0 { layer } else { tcp.numlayers };
        tcp.mct = fields.take(1);
        if tcp.mct > 1 {
            return None;
        }
        let style = tcp.csty & csty::PRT;
        let tccps = Arc::make_mut(&mut tcp.tccps);
        for tccp in tccps.iter_mut() {
            tccp.csty = style;
        }
        let (first, others) = tccps.split_first_mut()?;
        read_spcod_spcoc(first, reduce, fields)?;

        // opj_j2k_copy_tile_component_parameters
        let count = first.numresolutions as usize;
        for tccp in others {
            tccp.numresolutions = first.numresolutions;
            tccp.cblkw = first.cblkw;
            tccp.cblkh = first.cblkh;
            tccp.cblksty = first.cblksty;
            tccp.qmfbid = first.qmfbid;
            tccp.prcw[..count].copy_from_slice(&first.prcw[..count]);
            tccp.prch[..count].copy_from_slice(&first.prch[..count]);
        }
        Some(())
    }

    /// The size of the number of a component in a marker.
    fn comp_room(&self) -> usize {
        if self.numcomps() <= 256 { 1 } else { 2 }
    }

    /// `opj_j2k_read_coc`: the coding style of a component.
    fn read_coc(&mut self, data: &[u8]) -> Option<()> {
        let reduce = self.cp.reduce;
        let room = self.comp_room();
        if data.len() < room + 1 {
            return None;
        }
        let mut fields = Fields { data };
        let compno = fields.take(room) as usize;
        let tccp = Arc::make_mut(&mut self.current_tcp()?.tccps).get_mut(compno)?;
        tccp.csty = fields.take(1);
        read_spcod_spcoc(tccp, reduce, fields)
    }

    /// `opj_j2k_read_qcd`: the quantization of a tile.
    fn read_qcd(&mut self, data: &[u8]) -> Option<()> {
        let tccps = Arc::make_mut(&mut self.current_tcp()?.tccps);
        let (first, others) = tccps.split_first_mut()?;
        read_sqcd_sqcc(first, Fields { data })?;
        // opj_j2k_copy_tile_quantization_parameters
        for tccp in others {
            tccp.qntsty = first.qntsty;
            tccp.numgbits = first.numgbits;
            tccp.stepsizes = first.stepsizes;
        }
        Some(())
    }

    /// `opj_j2k_read_qcc`: the quantization of a component.
    fn read_qcc(&mut self, data: &[u8]) -> Option<()> {
        let room = self.comp_room();
        if data.len() < room {
            return None;
        }
        let mut fields = Fields { data };
        let compno = fields.take(room) as usize;
        let tccp = Arc::make_mut(&mut self.current_tcp()?.tccps).get_mut(compno)?;
        read_sqcd_sqcc(tccp, fields)
    }

    /// `opj_j2k_read_poc`: progression order changes.
    fn read_poc(&mut self, data: &[u8]) -> Option<()> {
        let nb_comp = self.numcomps() as u32;
        let room = self.comp_room();
        let chunk_size = 5 + 2 * room;
        if data.is_empty() || !data.len().is_multiple_of(chunk_size) {
            return None;
        }
        let tcp = self.current_tcp()?;
        let old_count = if tcp.poc { tcp.numpocs as usize + 1 } else { 0 };
        let count = old_count + data.len() / chunk_size;
        if count >= MAX_POCS {
            return None;
        }
        tcp.poc = true;
        tcp.pocs.truncate(old_count);
        for chunk in data.chunks_exact(chunk_size) {
            let mut fields = Fields { data: chunk };
            tcp.pocs.push(Poc {
                resno0: fields.take(1),
                compno0: fields.take(room),
                layno1: fields.take(2).min(tcp.numlayers),
                resno1: fields.take(1),
                compno1: fields.take(room).min(nb_comp),
                order: ProgressionOrder::from(fields.take(1)),
            });
        }
        tcp.numpocs = count as u32 - 1;
        Some(())
    }

    /// `opj_j2k_read_tlm`: the lengths of the tile-parts. Wrong ones are ignored.
    fn read_tlm(&mut self, data: &[u8]) -> Option<()> {
        if data.len() < 2 {
            return None;
        }
        if self.tlm.invalid {
            return Some(());
        }
        let mut fields = Fields { data };
        fields.take(1); // Ztlm
        let stlm = fields.take(1);
        let index_size = (stlm >> 4 & 3) as usize;
        let length_size = ((stlm >> 6 & 1) as usize + 1) * 2;
        if index_size == 3 || !fields.len().is_multiple_of(length_size + index_size) {
            self.tlm.invalid = true;
            return Some(());
        }
        while fields.len() > 0 {
            let tileno = match index_size {
                0 => self.tlm.entries.len() as u32,
                size => fields.take(size),
            };
            if tileno >= self.nb_tiles() {
                self.tlm.invalid = true;
                return Some(());
            }
            self.tlm.entries.push((tileno, fields.take(length_size)));
        }
        Some(())
    }

    /// `opj_j2k_build_tp_index_from_tlm`: the positions of the tile-parts.
    fn build_tp_index_from_tlm(&mut self, main_head_end: u64) {
        let tlm = &mut self.tlm;
        if tlm.entries.is_empty() {
            tlm.invalid = true;
        }
        if tlm.invalid {
            return;
        }
        let nb_tiles = (self.cp.tw * self.cp.th) as usize;
        if tlm.entries.len() < nb_tiles {
            tlm.invalid = true;
            return;
        }
        let mut tile_parts: Vec<Vec<(u64, u64)>> = vec![Vec::new(); nb_tiles];
        let mut offset = main_head_end;
        for (tileno, length) in &tlm.entries {
            let end = offset + u64::from(*length);
            tile_parts[*tileno as usize].push((offset, end));
            offset = end;
        }
        // A tile without tile-parts makes the list useless.
        if tile_parts.iter().any(Vec::is_empty) {
            tlm.invalid = true;
            return;
        }
        tlm.tile_parts = tile_parts;
    }

    /// `opj_j2k_read_plt`: the lengths of the packets, which are not used.
    fn read_plt(data: &[u8]) -> Option<()> {
        let (_, lengths) = data.split_first()?;
        let mut packet_len = 0u32;
        for byte in lengths {
            packet_len |= u32::from(byte & 0x7f);
            // The bits that do not fit are lost, as in the C code.
            packet_len = if byte & 0x80 != 0 { packet_len << 7 } else { 0 };
        }
        (packet_len == 0).then_some(())
    }

    /// `opj_j2k_read_ppm`: packed packet headers in the main header.
    fn read_ppm(&mut self, data: &[u8]) -> Option<()> {
        // At least the number of the marker and one more byte
        if data.len() < 2 {
            return None;
        }
        self.cp.ppm = true;
        add_packed_headers(&mut self.cp.ppm_markers, data)
    }

    /// `opj_j2k_merge_ppm`: puts the packed packet headers of all PPM markers together. The
    /// lengths in them can go over the end of a marker.
    fn merge_ppm(&mut self) -> Option<()> {
        if !self.cp.ppm {
            return Some(());
        }
        let mut merged = Vec::new();
        let mut remaining = 0;
        for data in std::mem::take(&mut self.cp.ppm_markers).iter().flatten() {
            let mut data = data.as_slice();
            loop {
                let (part, rest) = data.split_at(data.len().min(remaining));
                merged.extend_from_slice(part);
                remaining -= part.len();
                data = rest;
                if data.is_empty() {
                    break;
                }
                let (length, rest) = data.split_at_checked(4)?;
                remaining = read_bytes(length, 0, 4) as usize;
                data = rest;
            }
        }
        if remaining != 0 {
            return None;
        }
        self.cp.ppm_data = PackedHeaders {
            data: merged,
            pos: 0,
        };
        Some(())
    }

    /// `opj_j2k_read_ppt`: packed packet headers in the header of a tile-part.
    fn read_ppt(&mut self, data: &[u8]) -> Option<()> {
        if data.len() < 2 || self.cp.ppm {
            return None;
        }
        let tcp = self.tile_tcp(self.current_tile_number)?;
        tcp.ppt = true;
        add_packed_headers(&mut tcp.ppt_markers, data)
    }

    /// `opj_j2k_read_sot`: the start of a tile-part.
    fn read_sot(&mut self, data: &[u8]) -> Option<()> {
        let [tileno, tot_len, current_part, mut num_parts] = sot_values(data)?;
        self.current_tile_number = tileno;
        if tileno >= self.nb_tiles() {
            return None;
        }
        let correction = self.nb_tile_parts_correction;
        let tcp = self.tile_tcp(tileno)?;
        // The tile-parts of a tile are in order, and none is there twice.
        if tcp.current_tile_part_number + 1 != current_part as i32 {
            return None;
        }
        tcp.current_tile_part_number = current_part as i32;
        // Psot is zero or at least 14. Kakadu reads 12.
        if tot_len != 0 && tot_len < 14 && tot_len != 12 {
            return None;
        }
        if tcp.nb_tile_parts != 0 && current_part >= tcp.nb_tile_parts {
            self.last_tile_part = true;
            return None;
        }
        if num_parts != 0 {
            // TNsot can be right in one tile-part and zero in another one.
            num_parts += correction;
            if current_part >= num_parts {
                self.last_tile_part = true;
                return None;
            }
            tcp.nb_tile_parts = num_parts;
        }
        let is_last = tcp.nb_tile_parts != 0 && tcp.nb_tile_parts == current_part + 1;
        if is_last {
            self.can_decode = true;
        }
        if tot_len == 0 {
            // The last tile-part of the codestream
            self.last_tile_part = true;
        }
        // Wraps for no value that is allowed.
        self.sot_length = if self.last_tile_part {
            0
        } else {
            tot_len.wrapping_sub(12)
        };
        self.state = state::TPH;

        let (tile_x, tile_y) = (tileno % self.cp.tw, tileno / self.cp.tw);
        self.skip_data = tile_x < self.start_tile_x
            || tile_x >= self.end_tile_x
            || tile_y < self.start_tile_y
            || tile_y >= self.end_tile_y;

        // More tile-parts than the TLM markers list
        let listed = self.tlm.tile_parts.get(tileno as usize).map_or(0, Vec::len);
        if !self.tlm.invalid && num_parts as usize > listed {
            self.tlm.invalid = true;
        }
        Some(())
    }

    /// `opj_j2k_read_sod`: the data of a tile-part.
    fn read_sod(&mut self, stream: &mut Stream<'_>) -> Option<()> {
        if self.last_tile_part {
            // The end is behind the EOC marker. Without data this wraps.
            self.sot_length = (stream.bytes_left() as u32).wrapping_sub(2);
        } else if self.sot_length >= 2 {
            self.sot_length -= 2;
        }
        let sot_length = self.sot_length;
        let strict = self.cp.strict;
        let tcp = self.tile_tcp(self.current_tile_number)?;
        if sot_length != 0 {
            if sot_length as usize > stream.bytes_left() && strict {
                return None;
            }
            let tile_len = tcp.data.as_ref().map_or(0, Vec::len);
            let limit = u32::MAX - COMMON_CBLK_DATA_EXTRA;
            let length = u64::from(sot_length) + tile_len as u64;
            // The C code allocates what the header names, even if there is less data.
            let bytes = length + u64::from(COMMON_CBLK_DATA_EXTRA);
            if sot_length > limit
                || length > u64::from(limit)
                || !crate::intmath::allocation_fits(bytes)
            {
                return None;
            }
            tcp.data.get_or_insert_default();
        }
        let current_tile_part = tcp.current_tile_part_number;
        let current_pos = stream.tell() as u64 - 2;
        if let Some(tile_parts) = self
            .tlm
            .tile_parts
            .get_mut(self.current_tile_number as usize)
            && let Some(tile_part) = tile_parts.get_mut(current_tile_part as usize)
        {
            tile_part.1 = current_pos + u64::from(sot_length) + 2;
        }
        self.state = state::TPHSOT;
        if sot_length != 0 {
            let data = stream.read_up_to(sot_length as usize);
            if data.is_empty() {
                // Stream too short
                return None;
            }
            if data.len() != sot_length as usize {
                self.state = state::NEOC;
            }
            let tcp = self.tile_tcp(self.current_tile_number)?;
            tcp.data.get_or_insert_default().extend_from_slice(data);
        }
        Some(())
    }

    /// `opj_j2k_read_rgn`: a region of interest.
    fn read_rgn(&mut self, data: &[u8]) -> Option<()> {
        let room = self.comp_room();
        if data.len() != 2 + room {
            return None;
        }
        let mut fields = Fields { data };
        let compno = fields.take(room) as usize;
        fields.take(1); // Srgn
        let tccps = Arc::make_mut(&mut self.current_tcp()?.tccps);
        tccps.get_mut(compno)?.roishift = fields.take(1) as i32;
        Some(())
    }

    /// `opj_j2k_read_mct`: an array for a component transform.
    fn read_mct(&mut self, data: &[u8]) -> Option<()> {
        let records = Arc::make_mut(&mut self.current_tcp()?.records);
        if data.len() < 2 {
            return None;
        }
        let mut fields = Fields { data };
        // Data in more than one marker is not supported.
        if fields.take(2) != 0 {
            return Some(());
        }
        if data.len() <= 6 {
            return None;
        }
        let imct = fields.take(2);
        let index = imct & 0xff;
        let known = &records.mct[..records.nb_mct];
        let number = known.iter().position(|record| record.index == index);
        let at = number.unwrap_or(records.nb_mct);
        if records.mct.len() <= at {
            records.mct.resize_with(at + 1, MctRecord::default);
        }
        let record = &mut records.mct[at];
        record.data = None;
        record.index = index;
        record.element_type = match imct >> 10 & 3 {
            0 => MctElementType::Int16,
            1 => MctElementType::Int32,
            2 => MctElementType::Float,
            _ => MctElementType::Double,
        };
        if fields.take(2) != 0 {
            // More than one marker is not supported.
            return Some(());
        }
        record.data = Some(fields.data.into());
        if number.is_none() {
            records.nb_mct += 1;
        }
        Some(())
    }

    /// `opj_j2k_read_mcc`: a component collection for a component transform. What is not
    /// supported is ignored.
    fn read_mcc(&mut self, data: &[u8]) -> Option<()> {
        let records = Arc::make_mut(&mut self.current_tcp()?.records);
        if data.len() < 2 {
            return None;
        }
        let mut fields = Fields { data };
        if fields.take(2) != 0 {
            return Some(());
        }
        if data.len() < 7 {
            return None;
        }
        let index = fields.take(1);
        let known = &records.mcc[..records.nb_mcc];
        let number = known.iter().position(|record| record.index == index);
        let at = number.unwrap_or(records.nb_mcc);
        if records.mcc.len() <= at {
            records.mcc.resize_with(at + 1, MccRecord::default);
        }
        let record = &mut records.mcc[at];
        record.index = index;
        if fields.take(2) != 0 {
            return Some(());
        }
        let nb_collections = fields.take(2);
        if nb_collections > 1 {
            return Some(());
        }
        if nb_collections == 1 {
            if fields.len() < 3 {
                return None;
            }
            // Only array decorrelation is supported.
            if fields.take(1) != 1 {
                return Some(());
            }
            let nb_comps = fields.take(2);
            record.nb_comps = nb_comps & 0x7fff;
            let count = record.nb_comps;
            // Whether the components are in their order. Another one is not supported.
            let in_order = |fields: &mut Fields<'_>, size: usize| {
                (0..count).all(|compno| fields.take(size) == compno)
            };
            let size = 1 + (nb_comps >> 15) as usize;
            if fields.len() < size * count as usize + 2 {
                return None;
            }
            if !in_order(&mut fields, size) {
                return Some(());
            }
            let nb_comps = fields.take(2);
            if nb_comps & 0x7fff != count {
                return Some(());
            }
            let size = 1 + (nb_comps >> 15) as usize;
            if fields.len() < size * count as usize + 3 {
                return None;
            }
            if !in_order(&mut fields, size) {
                return Some(());
            }
            let tmcc = fields.take(3);
            record.decorrelation_array = None;
            record.offset_array = None;
            let known = &records.mct[..records.nb_mct];
            let find = |index: u32| known.iter().position(|record| record.index == index);
            if tmcc & 0xff != 0 {
                record.decorrelation_array = Some(find(tmcc & 0xff)?);
            }
            if tmcc >> 8 & 0xff != 0 {
                record.offset_array = Some(find(tmcc >> 8 & 0xff)?);
            }
        }
        if fields.len() != 0 {
            return None;
        }
        if number.is_none() {
            records.nb_mcc += 1;
        }
        Some(())
    }

    /// `opj_j2k_read_mco`: selects a component transform.
    fn read_mco(&mut self, data: &[u8]) -> Option<()> {
        let numcomps = self.numcomps();
        let tcp = self.current_tcp()?;
        let (nb_stages, stages) = data.split_first()?;
        // More than one stage is not supported.
        if *nb_stages > 1 {
            return Some(());
        }
        if stages.len() != usize::from(*nb_stages) {
            return None;
        }
        for tccp in Arc::make_mut(&mut tcp.tccps) {
            tccp.dc_level_shift = 0;
        }
        tcp.mct_decoding_matrix = None;
        for index in stages {
            add_mct(tcp, numcomps, u32::from(*index))?;
        }
        Some(())
    }

    /// `opj_j2k_read_cbd`: the bit depths of the components.
    fn read_cbd(&mut self, data: &[u8]) -> Option<()> {
        let image = self.private_image.as_mut()?;
        let mut fields = Fields { data };
        if data.len() != image.comps.len() + 2 || fields.take(2) as usize != image.comps.len() {
            return None;
        }
        for comp in &mut image.comps {
            let depth = fields.take(1);
            comp.sgnd = depth >> 7 != 0;
            comp.prec = (depth & 0x7f) + 1;
            if comp.prec > 31 {
                return None;
            }
        }
        Some(())
    }

    /// `opj_j2k_need_nb_tile_parts_correction`: finds files where TNsot is too small by one.
    fn need_nb_tile_parts_correction(mut stream: Stream<'_>, tileno: u32) -> Option<bool> {
        loop {
            // When the next marker is no SOT marker, all is well.
            if stream.read_u16() != Some(marker::SOT) {
                return Some(false);
            }
            if stream.read_u16()? != 10 {
                return None;
            }
            let [other, tot_len, current_part, num_parts] = sot_values(stream.read(8)?)?;
            if other == tileno {
                return Some(current_part == num_parts);
            }
            // The last tile-part, or a wrong length
            if tot_len < 14 || !stream.skip(tot_len - 12) {
                return Some(false);
            }
        }
    }

    /// `opj_j2k_read_tile_header`: reads the tile-parts until a tile can be decoded, and
    /// prepares the tile. Returns its number, or none in the inner option at the end.
    fn read_tile_header(&mut self, stream: &mut Stream<'_>) -> Option<Option<u32>> {
        let nb_tiles = self.nb_tiles();
        let mut current_marker = marker::SOT;
        if self.state == state::EOC {
            current_marker = marker::EOC;
        } else if self.state != state::TPHSOT {
            return None;
        }

        while !self.can_decode && current_marker != marker::EOC {
            if let Some(pos) = self
                .intersecting_tile_parts
                .get(self.idx_intersecting_tile_parts)
            {
                self.idx_intersecting_tile_parts += 1;
                stream.seek(*pos);
                current_marker = stream.read_u16()?;
                if current_marker != marker::SOT {
                    return None;
                }
            }

            // Reads the header of the tile-part.
            while current_marker != marker::SOD {
                if stream.bytes_left() == 0 {
                    self.state = state::NEOC;
                    break;
                }
                let marker_size = stream.read_u16()?;
                if marker_size < 2 {
                    return None;
                }
                // https://code.google.com/p/openjpeg/issues/detail?id=226
                if current_marker == 0x8080 && stream.bytes_left() == 0 {
                    self.state = state::NEOC;
                    break;
                }
                if self.state & state::TPH != 0 && self.sot_length != 0 {
                    self.sot_length = self.sot_length.checked_sub(marker_size + 2)?;
                }
                let states = marker_states(current_marker).unwrap_or(state::MH | state::TPH);
                if self.state & states == 0 {
                    return None;
                }
                let data = stream.read(marker_size as usize - 2)?;
                // An unknown marker is an error here.
                self.read_marker(current_marker, data)?;
                if self.skip_data {
                    if !stream.skip(self.sot_length) {
                        return None;
                    }
                    current_marker = marker::SOD;
                } else {
                    current_marker = stream.read_u16()?;
                }
            }
            if stream.bytes_left() == 0 && self.state == state::NEOC {
                break;
            }

            if self.skip_data {
                self.skip_data = false;
                self.can_decode = false;
                self.state = state::TPHSOT;
            } else {
                self.read_sod(stream)?;
                if self.can_decode && !self.nb_tile_parts_correction_checked {
                    self.nb_tile_parts_correction_checked = true;
                    let tileno = self.current_tile_number;
                    let nb_tile_parts = self.existing_tcp(tileno).map_or(0, |t| t.nb_tile_parts);
                    // Only files with several tile-parts were seen with the problem.
                    if nb_tile_parts != 1 && Self::need_nb_tile_parts_correction(*stream, tileno)? {
                        self.can_decode = false;
                        self.nb_tile_parts_correction = 1;
                        for tcp in self.tcps.iter_mut().flatten() {
                            if tcp.nb_tile_parts != 0 {
                                tcp.nb_tile_parts += 1;
                            }
                        }
                    }
                }
            }
            if !self.can_decode {
                match stream.read_u16() {
                    Some(next_marker) => current_marker = next_marker,
                    None => {
                        // Files of SPOT 6 have a last row of tiles where TPsot and TNsot are
                        // zero, and no EOC marker.
                        if self.current_tile_number + 1 != nb_tiles {
                            return None;
                        }
                        self.current_tile_number = (0..nb_tiles).find(|tileno| {
                            self.existing_tcp(*tileno).is_some_and(|tcp| {
                                tcp.current_tile_part_number == 0 && tcp.nb_tile_parts == 0
                            })
                        })?;
                        current_marker = marker::EOC;
                        self.state = state::EOC;
                    }
                }
            }
        }

        if current_marker == marker::EOC && self.state != state::EOC {
            self.current_tile_number = 0;
            self.state = state::EOC;
        }
        // Tiles with one tile-part where TPsot and TNsot are zero
        if !self.can_decode {
            let from = self.current_tile_number;
            let next = (from..nb_tiles).find(|tileno| {
                self.existing_tcp(*tileno)
                    .is_some_and(|tcp| tcp.data.is_some())
            });
            self.current_tile_number = next.unwrap_or(nb_tiles.max(from));
            if self.current_tile_number == nb_tiles {
                return Some(None);
            }
        }

        let tileno = self.current_tile_number;
        self.merge_ppt(tileno)?;
        self.tile_tcp(tileno)?;
        let tcp = self.tcps.get(tileno as usize)?.as_deref()?;
        self.tile = Tile::new(self.private_image.as_mut()?, &self.cp, tcp, tileno)?;
        self.state |= state::DATA;
        Some(Some(tileno))
    }

    /// `opj_j2k_merge_ppt`: puts the packed packet headers of all PPT markers together.
    fn merge_ppt(&mut self, tileno: u32) -> Option<()> {
        let tcp = self.tile_tcp(tileno)?;
        if tcp.ppt_data.is_some() {
            return None;
        }
        if tcp.ppt {
            let markers = std::mem::take(&mut tcp.ppt_markers);
            let data = markers.into_iter().flatten().flatten().collect();
            tcp.ppt_data = Some(PackedHeaders { data, pos: 0 });
        }
        Some(())
    }

    /// `opj_j2k_decode_tile`: decodes the tile, and reads the next marker.
    fn decode_tile(&mut self, tileno: u32, stream: &mut Stream<'_>) -> Option<()> {
        if self.state & state::DATA == 0 || tileno != self.current_tile_number {
            return None;
        }
        let mut tcp = self.tcps.get_mut(tileno as usize)?.take()?;
        let data = tcp.data.take()?;
        let mut ppm_data = std::mem::take(&mut self.cp.ppm_data);
        let mut ppt_data = tcp.ppt_data.take();
        let packed = if self.cp.ppm {
            Some(&mut ppm_data)
        } else {
            ppt_data.as_mut()
        };
        let image = &self.output_image;
        let window = Window {
            x0: image.x0,
            y0: image.y0,
            x1: image.x1,
            y1: image.y1,
        };
        let private_image = self.private_image.as_mut()?;
        if !self
            .tile
            .decode(private_image, &self.cp, &tcp, tileno, window, &data, packed)
        {
            return None;
        }
        self.cp.ppm_data = ppm_data;
        tcp.ppt_data = ppt_data;
        tcp.data = Some(data);
        self.tcps[tileno as usize] = Some(tcp);

        self.can_decode = false;
        self.state &= !state::DATA;
        if stream.bytes_left() == 0 && self.state == state::NEOC {
            return Some(());
        }
        if self.state != state::EOC {
            let Some(current_marker) = stream.read_u16() else {
                return (!self.cp.strict).then_some(());
            };
            if current_marker == marker::EOC {
                self.current_tile_number = 0;
                self.state = state::EOC;
            } else if current_marker != marker::SOT {
                if stream.bytes_left() != 0 {
                    return None;
                }
                self.state = state::NEOC;
            }
        }
        Some(())
    }

    /// `opj_j2k_update_image_data`: moves the samples of the tile to the image.
    fn update_image_data(&mut self) -> Option<()> {
        let whole = self.tile.whole_tile_decoding;
        let private_image = self.private_image.as_ref()?;
        self.has_old_data.resize(private_image.comps.len(), false);
        let comps = self.output_image.comps.iter_mut().zip(&private_image.comps);
        let tilecs = self.tile.comps.iter_mut().zip(&mut self.has_old_data);
        for ((dest, src), (tilec, has_old_data)) in comps.zip(tilecs) {
            dest.resno_decoded = src.resno_decoded;
            let last = tilec.last_resolution()?;
            let res = tilec.resolutions.get(src.resno_decoded as usize)?;
            let (area, stride) = if whole {
                (
                    [res.x0, res.y0, res.x1, res.y1].map(|at| at as u32),
                    last.width(),
                )
            } else {
                let stride = res.win_x1.wrapping_sub(res.win_x0);
                ([res.win_x0, res.win_y0, res.win_x1, res.win_y1], stride)
            };
            let TileComponent { data, data_win, .. } = tilec;
            let data = if whole { data } else { data_win };
            if data.is_none() && whole && *has_old_data {
                *data = Some(Vec::new());
            }
            let Some(src_data) = data else {
                continue;
            };
            if whole {
                *has_old_data = true;
            }
            if area.iter().any(|at| i32::try_from(*at).is_err()) {
                return None;
            }
            let x0_dest = uint_ceildivpow2(dest.x0, dest.factor);
            let y0_dest = uint_ceildivpow2(dest.y0, dest.factor);
            let hor = Overlap::new(area[0], area[2], x0_dest, dest.w)?;
            let ver = Overlap::new(area[1], area[3], y0_dest, dest.h)?;

            if dest.data.is_none()
                && (hor.src, ver.src, hor.dest, ver.dest) == (0, 0, 0, 0)
                && (stride, hor.len, ver.len) == (dest.w, dest.w, dest.h)
            {
                // The image is the tile, so its samples are not copied.
                src_data.truncate(dest.w as usize * dest.h as usize);
                dest.data = data.take();
                if whole {
                    *has_old_data = false;
                }
                continue;
            }
            if dest.data.is_none() {
                if dest.h == 0 || dest.w == 0 {
                    return None;
                }
                dest.data = Some(alloc_samples(dest.w, dest.h)?);
            }
            let Some(dest_data) = &mut dest.data else {
                return None;
            };
            let len = hor.len as usize;
            if len == 0 {
                continue;
            }
            for row in 0..ver.len as usize {
                let from = hor.src as usize + (ver.src as usize + row) * stride as usize;
                let to = hor.dest as usize + (ver.dest as usize + row) * dest.w as usize;
                let from = src_data.get(from..from + len)?;
                dest_data.get_mut(to..to + len)?.copy_from_slice(from);
            }
        }
        Some(())
    }

    /// `opj_j2k_set_decode_area`: chooses the part of the image to decode, in the reference
    /// grid, and updates the sizes in the header. All zero for the whole image.
    pub(crate) fn set_decode_area(&mut self, image: &mut Image, area: [i32; 4]) -> Option<()> {
        // A single tile that was read before can be decoded again.
        if !(self.nb_tiles() == 1 && self.existing_tcp(0).is_some_and(|tcp| tcp.data.is_some()))
            && self.state != state::TPHSOT
        {
            return None;
        }
        let private_image = self.private_image.as_ref()?;
        let cp = &self.cp;
        for comp in &mut image.comps {
            comp.factor = cp.reduce;
        }
        if area == [0; 4] {
            (self.start_tile_x, self.start_tile_y) = (0, 0);
            (self.end_tile_x, self.end_tile_y) = (cp.tw, cp.th);
            image.x0 = private_image.x0;
            image.y0 = private_image.y0;
            image.x1 = private_image.x1;
            image.y1 = private_image.y1;
            return update_image_dimensions(image);
        }
        // The left or the top border: the first tile and the position
        let start = |at: i32, low: u32, high: u32, origin: u32, size: u32| {
            let at = u32::try_from(at).ok().filter(|at| *at <= high)?;
            Some(if at < low {
                (0, low)
            } else {
                ((at - origin) / size, at)
            })
        };
        // The right or the bottom border: the number of tiles and the position
        let end = |at: i32, low: u32, high: u32, origin: u32, size: u32, count: u32| {
            let at = u32::try_from(at).ok().filter(|at| *at > 0 && *at >= low)?;
            Some(if at > high {
                (count, high)
            } else {
                (uint_ceildiv(at - origin, size), at)
            })
        };
        let (x0, x1) = (private_image.x0, private_image.x1);
        let (y0, y1) = (private_image.y0, private_image.y1);
        (self.start_tile_x, image.x0) = start(area[0], x0, x1, cp.tx0, cp.tdx)?;
        (self.start_tile_y, image.y0) = start(area[1], y0, y1, cp.ty0, cp.tdy)?;
        (self.end_tile_x, image.x1) = end(area[2], x0, x1, cp.tx0, cp.tdx, cp.tw)?;
        (self.end_tile_y, image.y1) = end(area[3], y0, y1, cp.ty0, cp.tdy, cp.th)?;
        update_image_dimensions(image)
    }

    /// The plan of `opj_j2k_decode_tiles` for an area that needs only some of the tiles: the
    /// positions of their tile-parts, if the file has a list of them. Returns the end of the
    /// last tile-part.
    fn plan_intersecting_tile_parts(&mut self) -> u64 {
        self.intersecting_tile_parts.clear();
        self.idx_intersecting_tile_parts = 0;
        let all = (self.start_tile_x, self.start_tile_y) == (0, 0)
            && (self.end_tile_x, self.end_tile_y) == (self.cp.tw, self.cp.th);
        if all || self.tlm.invalid {
            return 0;
        }
        let tile_parts = &self.tlm.tile_parts;
        let end_pos = tile_parts
            .iter()
            .filter_map(|parts| parts.last())
            .map(|part| part.1)
            .max();
        for y in self.start_tile_y..self.end_tile_y {
            for x in self.start_tile_x..self.end_tile_x {
                let parts = tile_parts.get((y * self.cp.tw + x) as usize);
                let starts = parts.into_iter().flatten().map(|part| part.0);
                self.intersecting_tile_parts.extend(starts);
            }
        }
        self.intersecting_tile_parts.sort_unstable();
        end_pos.unwrap_or(0)
    }

    /// `opj_j2k_decode_tiles`.
    fn decode_tiles(&mut self, stream: &mut Stream<'_>) -> Option<()> {
        let single_tile = self.nb_tiles() == 1;
        let image = &self.output_image;
        if single_tile
            && (self.cp.tx0, self.cp.ty0) == (0, 0)
            && (image.x0, image.y0, image.x1, image.y1) == (0, 0, self.cp.tdx, self.cp.tdy)
        {
            // The whole image is one tile, so its samples are not copied.
            let tileno = self.read_tile_header(stream)??;
            self.decode_tile(tileno, stream)?;
            let private_image = self.private_image.as_ref()?;
            let comps = self.output_image.comps.iter_mut().zip(&private_image.comps);
            for ((dest, src), tilec) in comps.zip(&mut self.tile.comps) {
                dest.data = tilec.data.take();
                dest.resno_decoded = src.resno_decoded;
            }
            return Some(());
        }

        let end_pos = self.plan_intersecting_tile_parts();
        let mut nr_tiles = 0;
        loop {
            let has_data = self.existing_tcp(0).is_some_and(|tcp| tcp.data.is_some());
            let tileno = if single_tile && has_data {
                self.current_tile_number = 0;
                self.state |= state::DATA;
                0
            } else {
                match self.read_tile_header(stream)? {
                    Some(tileno) => tileno,
                    None => break,
                }
            };
            self.decode_tile(tileno, stream)?;
            self.update_image_data()?;
            let (output, private) = (&self.output_image, self.private_image.as_ref()?);
            let whole_image = (output.x0, output.y0, output.x1, output.y1)
                == (private.x0, private.y0, private.x1, private.y1);
            // The data of a single tile is kept for another part of it.
            if !single_tile || whole_image {
                self.tile_tcp(tileno)?.data = None;
            }
            if stream.bytes_left() == 0 && self.state == state::NEOC {
                break;
            }
            nr_tiles += 1;
            if nr_tiles == self.nb_tiles() {
                break;
            }
            if !self.intersecting_tile_parts.is_empty()
                && self.idx_intersecting_tile_parts == self.intersecting_tile_parts.len()
            {
                stream.seek(end_pos + 2);
                break;
            }
        }
        // opj_j2k_are_all_used_components_decoded
        self.output_image
            .comps
            .iter()
            .all(|comp| comp.data.is_some())
            .then_some(())
    }

    /// `opj_j2k_decode`: decodes the area into the image.
    pub(crate) fn decode(&mut self, stream: &mut Stream<'_>, image: &mut Image) -> Option<()> {
        let reduce = self.cp.reduce;
        let private_image = self.private_image.as_ref()?;
        if image.comps.len() != private_image.comps.len() {
            return None;
        }
        // For callers that do not choose an area
        let factor_of = |image: &Image| image.comps.first().map(|comp| comp.factor);
        if reduce > 0
            && factor_of(private_image) == Some(reduce)
            && factor_of(image) == Some(0)
            && image.comps[0].data.is_none()
        {
            for comp in &mut image.comps {
                comp.factor = reduce;
            }
            update_image_dimensions(image)?;
        }
        self.output_image = image.copy_header();
        if self.decode_tiles(stream).is_none() {
            self.private_image = None;
            return None;
        }
        // opj_j2k_move_data_from_codec_to_output_image
        for (dest, src) in image.comps.iter_mut().zip(&mut self.output_image.comps) {
            dest.resno_decoded = src.resno_decoded;
            dest.data = src.data.take();
        }
        Some(())
    }
}

/// `opj_j2k_read_SPCod_SPCoc`: the coding style of a component.
fn read_spcod_spcoc(
    tccp: &mut ComponentCodingParameters,
    reduce: u32,
    mut fields: Fields<'_>,
) -> Option<()> {
    if fields.len() < 5 {
        return None;
    }
    tccp.numresolutions = fields.take(1) + 1;
    let count = tccp.numresolutions as usize;
    if count > MAX_RESOLUTIONS {
        return None;
    }
    // More resolutions to leave out than there are
    if reduce >= tccp.numresolutions {
        return None;
    }
    tccp.cblkw = fields.take(1) + 2;
    tccp.cblkh = fields.take(1) + 2;
    if tccp.cblkw > 10 || tccp.cblkh > 10 || tccp.cblkw + tccp.cblkh > 12 {
        return None;
    }
    tccp.cblksty = fields.take(1);
    if tccp.cblksty & cblksty::HTMIXED != 0 {
        return None;
    }
    tccp.qmfbid = fields.take(1);
    if tccp.qmfbid > 1 {
        return None;
    }
    if tccp.csty & csty::PRT != 0 {
        if fields.len() < count {
            return None;
        }
        for i in 0..count {
            let size = fields.take(1);
            // The exponent 0 is allowed for the lowest resolution only, table A.21.
            if i != 0 && (size & 0xf == 0 || size >> 4 == 0) {
                return None;
            }
            tccp.prcw[i] = size & 0xf;
            tccp.prch[i] = size >> 4;
        }
    } else {
        tccp.prcw[..count].fill(15);
        tccp.prch[..count].fill(15);
    }
    (fields.len() == 0).then_some(())
}

/// `opj_j2k_read_SQcd_SQcc`: the quantization of a component.
fn read_sqcd_sqcc(tccp: &mut ComponentCodingParameters, mut fields: Fields<'_>) -> Option<()> {
    if fields.len() < 1 {
        return None;
    }
    let sqcx = fields.take(1);
    tccp.qntsty = sqcx & 0x1f;
    tccp.numgbits = sqcx >> 5;
    let (num_band, size) = match tccp.qntsty {
        qntsty::NOQNT => (fields.len(), 1),
        qntsty::SIQNT => (1, 2),
        _ => (fields.len() / 2, 2),
    };
    if fields.len() < num_band * size {
        return None;
    }
    for bandno in 0..num_band {
        let value = fields.take(size);
        // More step sizes than there can be sub-bands are left out.
        if let Some(step) = tccp.stepsizes.get_mut(bandno) {
            *step = match size {
                1 => StepSize {
                    expn: (value >> 3) as i32,
                    mant: 0,
                },
                _ => StepSize {
                    expn: (value >> 11) as i32,
                    mant: value & 0x7ff,
                },
            };
        }
    }
    // The others follow from the first one.
    if tccp.qntsty == qntsty::SIQNT {
        let first = tccp.stepsizes[0];
        for (step, bandno) in tccp.stepsizes[1..].iter_mut().zip(0..) {
            *step = StepSize {
                expn: (first.expn - bandno / 3).max(0),
                mant: first.mant,
            };
        }
    }
    (fields.len() == 0).then_some(())
}

/// `opj_j2k_add_mct`: sets the matrix and the offsets of the component transform with this
/// index.
fn add_mct(tcp: &mut TileCodingParameters, numcomps: usize, index: u32) -> Option<()> {
    let records = Arc::clone(&tcp.records);
    // The loop of the C code compares the index with that of the first record only.
    let Some(record) = records.mcc[..records.nb_mcc]
        .first()
        .filter(|r| r.index == index)
    else {
        return Some(());
    };
    if record.nb_comps as usize != numcomps {
        return Some(());
    }
    if let Some(array) = record.decorrelation_array {
        let elements = records.mct.get(array)?.elements(numcomps * numcomps)?;
        tcp.mct_decoding_matrix = Some(elements.map(|element| element.to_float()).collect());
    }
    if let Some(array) = record.offset_array {
        let elements = records.mct.get(array)?.elements(numcomps)?;
        for (tccp, element) in Arc::make_mut(&mut tcp.tccps).iter_mut().zip(elements) {
            tccp.dc_level_shift = element.to_int();
        }
    }
    Some(())
}

/// `opj_j2k_update_image_dimensions`: sets the sizes of the components from the borders of the
/// image.
fn update_image_dimensions(image: &mut Image) -> Option<()> {
    let borders = [image.x0, image.y0, image.x1, image.y1];
    if !image.comps.is_empty() && borders.iter().any(|at| i32::try_from(*at).is_err()) {
        return None;
    }
    for comp in &mut image.comps {
        comp.x0 = uint_ceildiv(image.x0, comp.dx);
        comp.y0 = uint_ceildiv(image.y0, comp.dy);
        let factor = comp.factor as i32;
        let size = |start: u32, end: u32, d: u32| {
            let end = int_ceildivpow2(int_ceildiv(end as i32, d as i32), factor);
            u32::try_from(end - int_ceildivpow2(start as i32, factor)).ok()
        };
        comp.w = size(comp.x0, image.x1, comp.dx)?;
        comp.h = size(comp.y0, image.y1, comp.dy)?;
    }
    Some(())
}

/// Where a tile and the image overlap, in one direction.
struct Overlap {
    src: u32,
    dest: u32,
    len: u32,
}

impl Overlap {
    /// The part of `opj_j2k_update_image_data` that computes the offsets. The tile goes from
    /// `res0` to `res1`. None when the C code finds a negative size.
    fn new(res0: u32, res1: u32, dest0: u32, dest_len: u32) -> Option<Overlap> {
        let size = i64::from(res1) - i64::from(res0);
        let (res0, res1) = (i64::from(res0), i64::from(res1));
        let dest_start = i64::from(dest0);
        let dest_end = dest_start + i64::from(dest_len);
        let src = (dest_start - res0).max(0);
        let dest = (res0 - dest_start).max(0);
        let after = (res1 - dest_end).max(0);
        let len = size - src - after;
        let number = |value: i64| {
            u32::try_from(value)
                .ok()
                .filter(|value| *value <= 0x7fff_ffff)
        };
        Some(Overlap {
            src: number(src)?,
            dest: number(dest)?,
            len: number(len)?,
        })
    }
}
