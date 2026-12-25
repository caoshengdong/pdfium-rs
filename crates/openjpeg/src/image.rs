// The copyright in this software is being made available under the 2-clauses
// BSD License, included below. This software may be subject to other third
// party and contributor rights, including patent rights, and no such rights
// are granted under this license.
//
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
// Ported from PDFium: third_party/libopenjpeg/src/image.c

//! The decoded image.

use crate::intmath::{allocation_fits, uint_adds, uint_ceildiv, uint_ceildivpow2};
use crate::j2k::CodingParameters;

/// `OPJ_COLOR_SPACE`: the colour space that a JP2 file names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorSpace {
    /// `OPJ_CLRSPC_UNKNOWN`: not supported by the library.
    Unknown = -1,
    /// `OPJ_CLRSPC_UNSPECIFIED`: not specified in the codestream.
    #[default]
    Unspecified = 0,
    /// `OPJ_CLRSPC_SRGB`.
    Srgb = 1,
    /// `OPJ_CLRSPC_GRAY`.
    Gray = 2,
    /// `OPJ_CLRSPC_SYCC`: YUV.
    Sycc = 3,
    /// `OPJ_CLRSPC_EYCC`: e-YCC.
    Eycc = 4,
    /// `OPJ_CLRSPC_CMYK`.
    Cmyk = 5,
}

/// `opj_image_comp_t`: a component of an image.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageComponent {
    /// The horizontal distance of samples in the reference grid.
    pub dx: u32,
    /// The vertical distance of samples in the reference grid.
    pub dy: u32,
    /// The width of the data.
    pub w: u32,
    /// The height of the data.
    pub h: u32,
    /// The horizontal offset of the component.
    pub x0: u32,
    /// The vertical offset of the component.
    pub y0: u32,
    /// The number of bits of a sample.
    pub prec: u32,
    /// Whether the samples are signed.
    pub sgnd: bool,
    /// The number of the highest resolution that was decoded.
    pub resno_decoded: u32,
    /// The number of resolutions that are left out: each halves the size.
    pub factor: u32,
    /// `w * h` samples, or none when the component was not decoded.
    pub data: Option<Vec<i32>>,
    /// 0 for a colour channel, 1 for opacity, 2 for premultiplied opacity.
    pub alpha: u16,
}

/// `opj_image_t`: the image and what the file tells about its colours.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Image {
    /// The left border of the image in the reference grid.
    pub x0: u32,
    /// The top border.
    pub y0: u32,
    /// The right border.
    pub x1: u32,
    /// The bottom border.
    pub y1: u32,
    /// The colour space.
    pub color_space: ColorSpace,
    /// The components.
    pub comps: Vec<ImageComponent>,
    /// The ICC profile, empty when there is none.
    pub icc_profile: Vec<u8>,
}

impl Image {
    /// `opj_copy_image_header`: a copy without the samples.
    pub(crate) fn copy_header(&self) -> Image {
        let comps = self.comps.iter().map(ImageComponent::copy_header).collect();
        Image {
            comps,
            icc_profile: self.icc_profile.clone(),
            x0: self.x0,
            y0: self.y0,
            x1: self.x1,
            y1: self.y1,
            color_space: self.color_space,
        }
    }

    /// `opj_image_comp_header_update`: sets the sizes of the components from the tile grid.
    pub(crate) fn update_component_headers(&mut self, cp: &CodingParameters) {
        let x0 = cp.tx0.max(self.x0);
        let y0 = cp.ty0.max(self.y0);
        // Reading the SIZ marker has checked that these products do not overflow.
        let x1 = cp
            .tx0
            .wrapping_add((cp.tw.wrapping_sub(1)).wrapping_mul(cp.tdx));
        let y1 = cp
            .ty0
            .wrapping_add((cp.th.wrapping_sub(1)).wrapping_mul(cp.tdy));
        let x1 = uint_adds(x1, cp.tdx).min(self.x1);
        let y1 = uint_adds(y1, cp.tdy).min(self.y1);
        for comp in &mut self.comps {
            let comp_x0 = uint_ceildiv(x0, comp.dx);
            let comp_y0 = uint_ceildiv(y0, comp.dy);
            let comp_x1 = uint_ceildiv(x1, comp.dx);
            let comp_y1 = uint_ceildiv(y1, comp.dy);
            comp.w = uint_ceildivpow2(comp_x1.wrapping_sub(comp_x0), comp.factor);
            comp.h = uint_ceildivpow2(comp_y1.wrapping_sub(comp_y0), comp.factor);
            comp.x0 = comp_x0;
            comp.y0 = comp_y0;
        }
    }
}

impl ImageComponent {
    pub(crate) fn copy_header(&self) -> ImageComponent {
        ImageComponent {
            data: None,
            ..*self
        }
    }
}

/// `opj_image_data_alloc` for `width * height` samples, cleared. None when PDFium's allocator
/// refuses the size.
pub(crate) fn alloc_samples(width: u32, height: u32) -> Option<Vec<i32>> {
    let count = u64::from(width).checked_mul(u64::from(height))?;
    if !allocation_fits(count.checked_mul(4)?) {
        return None;
    }
    Some(vec![0; usize::try_from(count).ok()?])
}
