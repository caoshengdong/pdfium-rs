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
// Copyright (c) 2010-2011, Kaori Hagihara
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
// Ported from PDFium: third_party/libopenjpeg/src/jp2.c
// Ported from PDFium: third_party/libopenjpeg/src/jp2.h

//! The JP2 file format: boxes around a codestream, with the colour space, a palette, and what
//! the channels are for.

use crate::cio::{Stream, read_bytes};
use crate::image::{ColorSpace, Image, ImageComponent, alloc_samples};
use crate::j2k::J2k;

/// The types of the boxes.
mod box_type {
    pub(super) const JP: u32 = 0x6a50_2020;
    pub(super) const FTYP: u32 = 0x6674_7970;
    pub(super) const JP2H: u32 = 0x6a70_3268;
    pub(super) const IHDR: u32 = 0x6968_6472;
    pub(super) const COLR: u32 = 0x636f_6c72;
    pub(super) const JP2C: u32 = 0x6a70_3263;
    pub(super) const PCLR: u32 = 0x7063_6c72;
    pub(super) const CMAP: u32 = 0x636d_6170;
    pub(super) const CDEF: u32 = 0x6364_6566;
    pub(super) const BPCC: u32 = 0x6270_6363;
}

/// `JP2_STATE`: the boxes that were read, as bits.
mod state {
    pub(super) const NONE: u32 = 0;
    pub(super) const SIGNATURE: u32 = 1;
    pub(super) const FILE_TYPE: u32 = 2;
    pub(super) const HEADER: u32 = 4;
    pub(super) const CODESTREAM: u32 = 8;
    /// An unknown box. Sets the other bits as well.
    pub(super) const UNKNOWN: u32 = 0x7fff_ffff;
}

/// `opj_jp2_box_t`, with the size of the header of the box.
struct BoxHeader {
    length: u32,
    box_type: u32,
    header_size: u32,
}

/// `opj_jp2_cmap_comp_t`: how a channel comes from a component.
#[derive(Debug, Clone, Copy)]
struct ComponentMapping {
    cmp: u16,
    /// 0 for the samples of the component, 1 for a column of the palette.
    mtyp: u8,
    pcol: u8,
}

/// `opj_jp2_pclr_t`: the palette.
#[derive(Debug)]
struct Palette {
    entries: Vec<u32>,
    /// Whether the entries of a channel are signed, and their number of bits.
    channels: Vec<(bool, u8)>,
    cmap: Option<Vec<ComponentMapping>>,
}

/// `opj_jp2_cdef_info_t`: the definition of a channel.
#[derive(Debug, Clone, Copy)]
struct ChannelDefinition {
    cn: u16,
    typ: u16,
    asoc: u16,
}

/// `opj_jp2_t`: the decoder of a JP2 file.
#[derive(Debug)]
pub(crate) struct Jp2 {
    pub(crate) j2k: J2k,
    ignore_pclr_cmap_cdef: bool,
    /// The number of components in the IHDR box, or 0 when it was not read.
    numcomps: u32,
    has_jp2h: bool,
    state: u32,
    enumcs: u32,
    has_colr: bool,
    icc_profile: Vec<u8>,
    palette: Option<Palette>,
    channel_definitions: Option<Vec<ChannelDefinition>>,
}

/// `opj_jp2_read_boxhdr`: none at the end of the file.
fn read_box_header(stream: &mut Stream<'_>) -> Option<BoxHeader> {
    let header = stream.read(8)?;
    let length = read_bytes(header, 0, 4);
    let box_type = read_bytes(header, 4, 4);
    match length {
        0 => {
            // The last box
            let length = u32::try_from(stream.bytes_left()).ok()?.checked_add(8)?;
            Some(BoxHeader {
                length,
                box_type,
                header_size: 8,
            })
        }
        1 => {
            // The length has eight bytes. Only half of them are supported.
            let length = stream.read(8)?;
            if read_bytes(length, 0, 4) != 0 {
                return None;
            }
            Some(BoxHeader {
                length: read_bytes(length, 4, 4),
                box_type,
                header_size: 16,
            })
        }
        _ => Some(BoxHeader {
            length,
            box_type,
            header_size: 8,
        }),
    }
}

/// `opj_jp2_read_boxhdr_char`: the header of a box in the JP2 header box.
fn read_inner_box_header(data: &[u8]) -> Option<BoxHeader> {
    if data.len() < 8 {
        return None;
    }
    let mut header = BoxHeader {
        length: read_bytes(data, 0, 4),
        box_type: read_bytes(data, 4, 4),
        header_size: 8,
    };
    if header.length == 1 {
        if data.len() < 16 || read_bytes(data, 8, 4) != 0 {
            return None;
        }
        header.length = read_bytes(data, 12, 4);
        header.header_size = 16;
    }
    (header.length >= header.header_size).then_some(header)
}

/// Whether the box has a handler in `jp2_img_header`: the boxes of the JP2 header box.
fn is_image_header_box(box_type: u32) -> bool {
    use box_type::{BPCC, CDEF, CMAP, COLR, IHDR, PCLR};
    matches!(box_type, IHDR | COLR | BPCC | PCLR | CMAP | CDEF)
}

impl Jp2 {
    /// `opj_jp2_create` and `opj_jp2_setup_decoder`.
    pub(crate) fn new(j2k: J2k, ignore_pclr_cmap_cdef: bool) -> Jp2 {
        Jp2 {
            j2k,
            ignore_pclr_cmap_cdef,
            numcomps: 0,
            has_jp2h: false,
            state: state::NONE,
            enumcs: 0,
            has_colr: false,
            icc_profile: Vec::new(),
            palette: None,
            channel_definitions: None,
        }
    }

    /// `opj_jp2_read_header`: reads the boxes before the codestream, and its main header.
    pub(crate) fn read_header(&mut self, stream: &mut Stream<'_>) -> Option<Image> {
        self.read_boxes(stream)?;
        if !self.has_jp2h || self.numcomps == 0 {
            return None;
        }
        let mut image = self.j2k.read_header(stream)?;
        image.color_space = match self.enumcs {
            16 => ColorSpace::Srgb,
            17 => ColorSpace::Gray,
            18 => ColorSpace::Sycc,
            24 => ColorSpace::Eycc,
            12 => ColorSpace::Cmyk,
            _ => ColorSpace::Unknown,
        };
        image.icc_profile = std::mem::take(&mut self.icc_profile);
        Some(image)
    }

    /// `opj_jp2_decode`.
    pub(crate) fn decode(&mut self, stream: &mut Stream<'_>, image: &mut Image) -> Option<()> {
        self.j2k.decode(stream, image)?;
        self.apply_color_postprocessing(image)
    }

    /// `opj_jp2_end_decompress`: reads the boxes after the codestream.
    pub(crate) fn end_decompress(&mut self, stream: &mut Stream<'_>) -> Option<()> {
        self.read_boxes(stream)
    }

    /// `opj_jp2_read_header_procedure`: reads boxes up to the next codestream, or to the end.
    fn read_boxes(&mut self, stream: &mut Stream<'_>) -> Option<()> {
        while let Some(header) = read_box_header(stream) {
            let BoxHeader {
                length,
                box_type,
                header_size,
            } = header;
            if box_type == box_type::JP2C {
                if self.state & state::HEADER == 0 {
                    return None;
                }
                self.state |= state::CODESTREAM;
                return Some(());
            }
            let size = length.checked_sub(header_size)?;
            let misplaced = is_image_header_box(box_type);
            if misplaced && self.state & state::HEADER == 0 {
                self.state |= state::UNKNOWN;
                if !stream.skip(size) {
                    return None;
                }
                continue;
            }
            match box_type {
                box_type::JP => self.read_jp(stream.read(size as usize)?)?,
                box_type::FTYP => self.read_ftyp(stream.read(size as usize)?)?,
                box_type::JP2H => self.read_jp2h(stream.read(size as usize)?)?,
                // Reads it anyway, as the JP2 header box was there.
                _ if misplaced => {
                    self.read_image_header_box(box_type, stream.read(size as usize)?)?
                }
                _ => {
                    if self.state & state::SIGNATURE == 0 || self.state & state::FILE_TYPE == 0 {
                        return None;
                    }
                    // This sets the bit of the codestream too, so a box that is cut off is no
                    // error from here on. The codestream is missing then.
                    self.state |= state::UNKNOWN;
                    if !stream.skip(size) {
                        return Some(());
                    }
                }
            }
        }
        Some(())
    }

    /// `opj_jp2_read_jp`: the signature.
    fn read_jp(&mut self, data: &[u8]) -> Option<()> {
        if self.state != state::NONE || data != [0x0d, 0x0a, 0x87, 0x0a] {
            return None;
        }
        self.state |= state::SIGNATURE;
        Some(())
    }

    /// `opj_jp2_read_ftyp`: the file type, which is not used.
    fn read_ftyp(&mut self, data: &[u8]) -> Option<()> {
        if self.state != state::SIGNATURE || data.len() < 8 || !data.len().is_multiple_of(4) {
            return None;
        }
        self.state |= state::FILE_TYPE;
        Some(())
    }

    /// `opj_jp2_read_jp2h`: the JP2 header box with the boxes in it.
    fn read_jp2h(&mut self, mut data: &[u8]) -> Option<()> {
        if self.state & state::FILE_TYPE == 0 {
            return None;
        }
        let mut has_ihdr = false;
        while !data.is_empty() {
            let header = read_inner_box_header(data)?;
            let (inner, rest) = data.split_at_checked(header.length as usize)?;
            if is_image_header_box(header.box_type) {
                self.read_image_header_box(header.box_type, &inner[header.header_size as usize..])?;
            }
            has_ihdr |= header.box_type == box_type::IHDR;
            data = rest;
        }
        if !has_ihdr {
            return None;
        }
        self.state |= state::HEADER;
        self.has_jp2h = true;
        Some(())
    }

    /// The handlers of `jp2_img_header`.
    fn read_image_header_box(&mut self, box_type: u32, data: &[u8]) -> Option<()> {
        match box_type {
            box_type::IHDR => self.read_ihdr(data),
            box_type::COLR => self.read_colr(data),
            // opj_jp2_read_bpcc: the bit depths are not used.
            box_type::BPCC => (data.len() == self.numcomps as usize).then_some(()),
            box_type::PCLR => self.read_pclr(data),
            box_type::CMAP => self.read_cmap(data),
            box_type::CDEF => self.read_cdef(data),
            _ => None,
        }
    }

    /// `opj_jp2_read_ihdr`: the size of the image. A second box is ignored.
    fn read_ihdr(&mut self, data: &[u8]) -> Option<()> {
        if self.numcomps != 0 {
            return Some(());
        }
        if data.len() != 14 {
            return None;
        }
        let h = read_bytes(data, 0, 4);
        let w = read_bytes(data, 4, 4);
        let numcomps = read_bytes(data, 8, 2);
        if h < 1 || w < 1 || !(1..=16384).contains(&numcomps) {
            return None;
        }
        self.numcomps = numcomps;
        self.j2k.ihdr_w = w;
        self.j2k.ihdr_h = h;
        Some(())
    }

    /// `opj_jp2_read_pclr`: the palette.
    fn read_pclr(&mut self, data: &[u8]) -> Option<()> {
        if self.palette.is_some() || data.len() < 3 {
            return None;
        }
        let nr_entries = read_bytes(data, 0, 2) as usize;
        let nr_channels = read_bytes(data, 2, 1) as usize;
        if nr_entries == 0 || nr_entries > 1024 || nr_channels == 0 {
            return None;
        }
        let (channels, mut data) = data[3..].split_at_checked(nr_channels)?;
        let channels: Vec<(bool, u8)> = channels
            .iter()
            .map(|b| (b & 0x80 != 0, (b & 0x7f) + 1))
            .collect();
        let row_size: usize = channels.iter().map(|(_, size)| entry_size(*size)).sum();
        if data.len() < row_size * nr_entries {
            return None;
        }
        let mut entries = Vec::with_capacity(nr_entries * nr_channels);
        for _ in 0..nr_entries {
            for (_, size) in &channels {
                let (value, rest) = data.split_at_checked(entry_size(*size))?;
                entries.push(read_bytes(value, 0, value.len()));
                data = rest;
            }
        }
        self.palette = Some(Palette {
            entries,
            channels,
            cmap: None,
        });
        Some(())
    }

    /// `opj_jp2_read_cmap`: how the channels come from the components and the palette.
    fn read_cmap(&mut self, data: &[u8]) -> Option<()> {
        // The box is after the palette, and there is only one.
        let palette = self
            .palette
            .as_mut()
            .filter(|palette| palette.cmap.is_none())?;
        let data = data.get(..palette.channels.len() * 4)?;
        // PDFium's patch 0007 reads the number of the component with `opj_read_bytes_BE`, which
        // is for big-endian processors. On all others the two bytes go to the upper half of the
        // value, and the lower half, which is kept, is zero. So every channel comes from the
        // first component, whatever the box says.
        let mapping = data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|entry| ComponentMapping {
                cmp: 0,
                mtyp: entry[2],
                pcol: entry[3],
            });
        palette.cmap = Some(mapping.collect());
        Some(())
    }

    /// `opj_jp2_read_cdef`: the definitions of the channels.
    fn read_cdef(&mut self, data: &[u8]) -> Option<()> {
        if self.channel_definitions.is_some() || data.len() < 2 {
            return None;
        }
        let count = read_bytes(data, 0, 2) as usize;
        if count == 0 {
            return None;
        }
        let entries = data.get(2..2 + count * 6)?.as_chunks::<6>().0.iter();
        let definitions = entries.map(|entry| ChannelDefinition {
            cn: read_bytes(entry, 0, 2) as u16,
            typ: read_bytes(entry, 2, 2) as u16,
            asoc: read_bytes(entry, 4, 2) as u16,
        });
        self.channel_definitions = Some(definitions.collect());
        Some(())
    }

    /// `opj_jp2_read_colr`: the colour space. Only the first box counts.
    fn read_colr(&mut self, data: &[u8]) -> Option<()> {
        if data.len() < 3 {
            return None;
        }
        if self.has_colr {
            return Some(());
        }
        match data[0] {
            1 => {
                if data.len() < 7 {
                    return None;
                }
                // For CIELab, 14, the C code puts the numbers of the box into the buffer of the
                // ICC profile, with a length of zero. PDFium does not use them.
                self.enumcs = read_bytes(data, 3, 4);
                self.has_colr = true;
            }
            2 => {
                self.icc_profile = data[3..].to_vec();
                self.has_colr = true;
            }
            // Other methods are ignored.
            _ => {}
        }
        Some(())
    }

    /// `opj_jp2_apply_color_postprocessing`.
    fn apply_color_postprocessing(&mut self, image: &mut Image) -> Option<()> {
        if self.ignore_pclr_cmap_cdef {
            return Some(());
        }
        self.check_color(image)?;
        // Part 1, I.5.3.4: either both or none
        if self
            .palette
            .as_ref()
            .is_some_and(|palette| palette.cmap.is_none())
        {
            self.palette = None;
        }
        if let Some(palette) = &self.palette {
            apply_pclr(image, palette)?;
        }
        if let Some(definitions) = self.channel_definitions.take() {
            apply_cdef(image, definitions);
        }
        Some(())
    }

    /// `opj_jp2_check_color`: checks the numbers in the boxes about channels.
    fn check_color(&mut self, image: &Image) -> Option<()> {
        let cmap = self
            .palette
            .as_mut()
            .and_then(|palette| palette.cmap.as_mut());
        if let Some(definitions) = &self.channel_definitions {
            // The definitions are for the mapped channels, if there are any.
            let nr_channels = cmap.as_ref().map_or(image.comps.len(), |cmap| cmap.len());
            let mut is_defined = vec![false; nr_channels];
            for definition in definitions {
                *is_defined.get_mut(usize::from(definition.cn))? = true;
                let asoc = usize::from(definition.asoc);
                if asoc != 65535 && asoc > nr_channels {
                    return None;
                }
            }
            // The list has to be complete.
            if is_defined.contains(&false) {
                return None;
            }
        }

        let Some(cmap) = cmap else {
            return Some(());
        };
        let mut is_sane = cmap
            .iter()
            .all(|entry| usize::from(entry.cmp) < image.comps.len());
        let mut is_used = vec![false; cmap.len()];
        for (i, entry) in cmap.iter().enumerate() {
            let pcol = usize::from(entry.pcol);
            // I.5.3.5: for direct use the column is zero. For the palette, the library supports
            // only the same number for the channel and the column.
            let is_right = match entry.mtyp {
                0 => pcol == 0,
                1 => pcol == i && !is_used[pcol],
                _ => false,
            };
            if is_right {
                is_used[pcol] = true;
            } else {
                is_sane = false;
            }
        }
        if cmap
            .iter()
            .zip(&is_used)
            .any(|(entry, is_used)| !is_used && entry.mtyp != 0)
        {
            is_sane = false;
        }
        if is_sane && image.comps.len() == 1 && is_used.contains(&false) {
            // A strange mapping. Corrects it.
            for (i, entry) in cmap.iter_mut().enumerate() {
                entry.mtyp = 1;
                entry.pcol = i as u8;
            }
        }
        is_sane.then_some(())
    }
}

/// The number of bytes of a palette entry with this number of bits.
fn entry_size(bits: u8) -> usize {
    usize::from(bits).div_ceil(8).min(4)
}

/// `opj_jp2_apply_pclr`: replaces the components by the mapped channels.
fn apply_pclr(image: &mut Image, palette: &Palette) -> Option<()> {
    let cmap = palette.cmap.as_ref()?;
    for entry in cmap {
        let comp = image.comps.get(usize::from(entry.cmp))?;
        comp.data.as_ref()?;
        if comp.w.checked_mul(comp.h)? > u32::MAX / 4 || comp.w == 0 || comp.h == 0 {
            return None;
        }
    }
    let nr_channels = palette.channels.len();
    let top = palette.entries.len() / nr_channels - 1;
    let mut new_comps = Vec::with_capacity(nr_channels);
    for (entry, (sgnd, prec)) in cmap.iter().zip(&palette.channels) {
        let old: &ImageComponent = image.comps.get(usize::from(entry.cmp))?;
        let mut data = alloc_samples(old.w, old.h)?;
        let src = old.data.as_deref()?;
        if entry.mtyp == 0 {
            for (to, from) in data.iter_mut().zip(src) {
                *to = *from;
            }
        } else {
            let column = usize::from(entry.pcol);
            for (to, from) in data.iter_mut().zip(src) {
                let index = usize::try_from(*from).unwrap_or(0).min(top);
                *to = palette.entries[index * nr_channels + column] as i32;
            }
        }
        new_comps.push(ImageComponent {
            prec: u32::from(*prec),
            sgnd: *sgnd,
            data: Some(data),
            ..old.copy_header()
        });
    }
    image.comps = new_comps;
    Some(())
}

/// `opj_jp2_apply_cdef`: puts the colour channels in their order, and marks the opacity.
fn apply_cdef(image: &mut Image, mut definitions: Vec<ChannelDefinition>) {
    for i in 0..definitions.len() {
        let ChannelDefinition { cn, typ, asoc } = definitions[i];
        if usize::from(cn) >= image.comps.len() {
            continue;
        }
        if asoc == 0 || asoc == 65535 {
            image.comps[usize::from(cn)].alpha = typ;
            continue;
        }
        let acn = asoc - 1;
        if usize::from(acn) >= image.comps.len() {
            continue;
        }
        // Swaps only colour channels.
        if cn != acn && typ == 0 {
            image.comps.swap(usize::from(cn), usize::from(acn));
            // The definitions that follow are for the swapped channels too.
            for other in &mut definitions[i + 1..] {
                if other.cn == cn {
                    other.cn = acn;
                } else if other.cn == acn {
                    other.cn = cn;
                }
            }
        }
        image.comps[usize::from(cn)].alpha = typ;
    }
}
