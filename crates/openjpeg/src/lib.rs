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
// Copyright (c) 2008, Jerome Fimes, Communications & Systemes <jerome.fimes@c-s.fr>
// Copyright (c) 2010-2011, Kaori Hagihara
// Copyright (c) 2011-2012, Centre National d'Etudes Spatiales (CNES), France
// Copyright (c) 2012, CS Systemes d'Information, France
// Copyright (c) 2008, 2011-2012, Centre National d'Etudes Spatiales (CNES), FR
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
// Ported from PDFium: third_party/libopenjpeg/src/openjpeg.h
// Ported from PDFium: third_party/libopenjpeg/src/openjpeg.c

//! The JPEG 2000 decoder of OpenJPEG 2.5.4 as PDFium carries it (third_party/libopenjpeg).
//!
//! Decodes codestreams and JP2 files from memory, with High Throughput code-blocks:
//!
//! ```
//! # fn decode(data: Vec<u8>) -> Option<openjpeg::Image> {
//! let mut decoder = openjpeg::Decoder::new(data, openjpeg::Format::Jp2, Default::default());
//! let mut image = decoder.read_header()?;
//! let done = decoder.set_decode_area(&mut image, [0; 4])
//!     && decoder.decode(&mut image)
//!     && decoder.end_decompress();
//! done.then_some(image)
//! # }
//! # assert!(decode(b"not an image".to_vec()).is_none());
//! ```
//!
//! Encoding, threads, the index of the codestream, single tiles and the messages are left out.

mod bio;
mod cio;
mod dwt;
mod ht_dec;
mod image;
mod intmath;
mod j2k;
mod jp2;
mod mct;
mod mqc;
mod pi;
mod sparse_array;
mod t1;
mod t1_ht_luts;
mod t1_luts;
mod t2;
mod tcd;
mod tgt;

pub use image::{ColorSpace, Image, ImageComponent};

use cio::Stream;
use j2k::J2k;
use jp2::Jp2;

/// `OPJ_CODEC_FORMAT`: the format of the data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// `OPJ_CODEC_J2K`: a codestream.
    J2k,
    /// `OPJ_CODEC_JP2`: a file with boxes.
    Jp2,
}

/// `opj_dparameters_t`: the choices of the caller. The default decodes everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Parameters {
    /// `cp_reduce`: the number of the highest resolutions to leave out. Each halves the size.
    /// An image that does not have more resolutions than this cannot be decoded.
    pub reduce: u32,
    /// `cp_layer`: the number of quality layers to decode, or 0 for all.
    pub layer: u32,
    /// `OPJ_DPARAMETERS_IGNORE_PCLR_CMAP_CDEF_FLAG`: leaves the components as they are in the
    /// codestream, without the palette and the channel definitions of the JP2 file.
    pub ignore_pclr_cmap_cdef: bool,
}

/// The bytes of samples that are allowed for data of any size.
const MIN_SAMPLE_LIMIT: u64 = 1 << 30;

#[derive(Debug)]
enum Codec {
    J2k(Box<J2k>),
    Jp2(Box<Jp2>),
}

/// `opj_codec_t` with its `opj_stream_t`: a decoder for data in memory.
#[derive(Debug)]
pub struct Decoder {
    codec: Codec,
    data: Vec<u8>,
    /// The position in the data.
    pos: usize,
}

impl Decoder {
    /// `opj_create_decompress` and `opj_setup_decoder`.
    pub fn new(data: Vec<u8>, format: Format, parameters: Parameters) -> Decoder {
        let j2k = J2k::new(parameters.reduce, parameters.layer);
        let codec = match format {
            Format::J2k => Codec::J2k(Box::new(j2k)),
            Format::Jp2 => Codec::Jp2(Box::new(Jp2::new(j2k, parameters.ignore_pclr_cmap_cdef))),
        };
        Decoder {
            codec,
            data,
            pos: 0,
        }
    }

    fn j2k(&mut self) -> &mut J2k {
        match &mut self.codec {
            Codec::J2k(j2k) => j2k,
            Codec::Jp2(jp2) => &mut jp2.j2k,
        }
    }

    /// Runs a step that reads the data, and keeps the position.
    fn with_stream<T>(&mut self, step: impl FnOnce(&mut Codec, &mut Stream<'_>) -> T) -> T {
        let mut stream = Stream::new(&self.data);
        stream.seek(self.pos as u64);
        let result = step(&mut self.codec, &mut stream);
        self.pos = stream.tell();
        result
    }

    /// `opj_decoder_set_strict_mode`: whether data that is cut off is an error. That is the
    /// default. Setting the strict mode also stops looking for files that count their
    /// tile-parts wrongly.
    pub fn set_strict_mode(&mut self, strict: bool) {
        self.j2k().set_strict_mode(strict);
    }

    /// `opj_read_header`: reads the headers. Returns the image without its samples, or none when
    /// the data is no image that is supported.
    pub fn read_header(&mut self) -> Option<Image> {
        self.with_stream(|codec, stream| match codec {
            Codec::J2k(j2k) => j2k.read_header(stream),
            Codec::Jp2(jp2) => jp2.read_header(stream),
        })
    }

    /// `opj_set_decode_area`: chooses the part of the image to decode, as left, top, right and
    /// bottom in the reference grid, or all zero for the whole image. Sets the sizes in the
    /// image to the area, with the reduced resolution.
    pub fn set_decode_area(&mut self, image: &mut Image, area: [i32; 4]) -> bool {
        self.j2k().set_decode_area(image, area).is_some()
    }

    /// `opj_decode`: decodes the samples into the image. False when the data is damaged; the
    /// samples are of no use then.
    ///
    /// An image that needs more than a gigabyte, and more than 65536 times the size of the data,
    /// fails too. The C library has no such limit: a damaged file of a few hundred bytes can
    /// make it fill many gigabytes.
    pub fn decode(&mut self, image: &mut Image) -> bool {
        let sample_bytes = |comp: &ImageComponent| {
            u64::from(comp.w)
                .saturating_mul(u64::from(comp.h))
                .saturating_mul(4)
        };
        let needed = image
            .comps
            .iter()
            .map(sample_bytes)
            .fold(0, u64::saturating_add);
        if needed > MIN_SAMPLE_LIMIT.max((self.data.len() as u64).saturating_mul(65536)) {
            return false;
        }
        let decoded = self.with_stream(|codec, stream| match codec {
            Codec::J2k(j2k) => j2k.decode(stream, image),
            Codec::Jp2(jp2) => jp2.decode(stream, image),
        });
        decoded.is_some()
    }

    /// `opj_end_decompress`: reads what follows the codestream. False when it is damaged.
    pub fn end_decompress(&mut self) -> bool {
        let done = self.with_stream(|codec, stream| match codec {
            Codec::J2k(_) => Some(()),
            Codec::Jp2(jp2) => jp2.end_decompress(stream),
        });
        done.is_some()
    }
}
