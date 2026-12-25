// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jpx/cjpx_decoder.cpp, cjpx_decoder.h

//! `CJPX_Decoder`: the JPXDecode filter (JPEG 2000), on the port of OpenJPEG in the `openjpeg`
//! crate.
//!
//! The callbacks of core/fxcodec/jpx/jpx_decode_utils, which let OpenJPEG read from memory, are
//! not needed: the port reads from a slice.

use openjpeg::{Format, Image, ImageComponent, Parameters};

use crate::fxcrt_standin::calculate_pitch32;

/// OpenJPEG's `OPJ_COLOR_SPACE`, which `JpxImageInfo` reports
/// (`COLOR_SPACE` in the C++).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorSpace {
    /// `OPJ_CLRSPC_UNKNOWN`: not supported by the library.
    Unknown = -1,
    /// `OPJ_CLRSPC_UNSPECIFIED`: not specified in the codestream.
    #[default]
    Unspecified = 0,
    /// `OPJ_CLRSPC_SRGB`
    Srgb = 1,
    /// `OPJ_CLRSPC_GRAY`
    Gray = 2,
    /// `OPJ_CLRSPC_SYCC`
    Sycc = 3,
    /// `OPJ_CLRSPC_EYCC`
    Eycc = 4,
    /// `OPJ_CLRSPC_CMYK`
    Cmyk = 5,
}

impl From<openjpeg::ColorSpace> for ColorSpace {
    fn from(color_space: openjpeg::ColorSpace) -> ColorSpace {
        match color_space {
            openjpeg::ColorSpace::Unknown => ColorSpace::Unknown,
            openjpeg::ColorSpace::Unspecified => ColorSpace::Unspecified,
            openjpeg::ColorSpace::Srgb => ColorSpace::Srgb,
            openjpeg::ColorSpace::Gray => ColorSpace::Gray,
            openjpeg::ColorSpace::Sycc => ColorSpace::Sycc,
            openjpeg::ColorSpace::Eycc => ColorSpace::Eycc,
            openjpeg::ColorSpace::Cmyk => ColorSpace::Cmyk,
        }
    }
}

/// `CJPX_Decoder::ColorSpaceOption`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorSpaceOption {
    None,
    Normal,
    Indexed,
}

/// `CJPX_Decoder::JpxImageInfo`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JpxImageInfo {
    pub width: u32,
    pub height: u32,
    pub channels: u32,
    pub colorspace: ColorSpace,
}

/// `CJPX_Decoder`
#[derive(Debug)]
pub struct Decoder {
    /// The codec with its stream, until the image is decoded.
    codec: Option<openjpeg::Decoder>,
    /// None after `start_decode` failed.
    image: Option<Image>,
}

impl Decoder {
    /// `CJPX_Decoder::kMaxResolutionsToSkip`: calculated as log2(2^32 / 1),
    /// where 2^32 is the largest image dimension and 1 is the smallest
    /// required size.
    pub const MAX_RESOLUTIONS_TO_SKIP: u8 = 32;

    /// `CJPX_Decoder::Create`: a decoder for the JPEG 2000 data `src_span`, a
    /// JP2 file or a codestream. Reads the headers; none if they are wrong.
    ///
    /// Each of the `resolution_levels_to_skip` halves the size of the image.
    /// Without `strict_mode`, data that is cut off is decoded as far as it
    /// goes.
    pub fn create(
        src_span: &[u8],
        option: ColorSpaceOption,
        resolution_levels_to_skip: u8,
        strict_mode: bool,
    ) -> Option<Decoder> {
        const JP2_HEADER: [u8; 12] = [
            0x00, 0x00, 0x00, 0x0c, 0x6a, 0x50, 0x20, 0x20, 0x0d, 0x0a, 0x87, 0x0a,
        ];
        if src_span.len() < JP2_HEADER.len()
            || resolution_levels_to_skip > Decoder::MAX_RESOLUTIONS_TO_SKIP
        {
            return None;
        }

        let format = if src_span.starts_with(&JP2_HEADER) {
            Format::Jp2
        } else {
            Format::J2k
        };
        let parameters = Parameters {
            reduce: u32::from(resolution_levels_to_skip),
            layer: 0,
            ignore_pclr_cmap_cdef: option == ColorSpaceOption::Indexed,
        };
        let mut codec = openjpeg::Decoder::new(src_span.to_vec(), format, parameters);

        // For https://crbug.com/42270564
        if !strict_mode {
            codec.set_strict_mode(false);
        }

        let image = codec.read_header()?;
        const MAX_DIMENSION: u32 = 64 * 1024 * 1024 - 1;
        let is_valid = |start: u32, end: u32| start < end && end - start <= MAX_DIMENSION;
        if !is_valid(image.x0, image.x1) || !is_valid(image.y0, image.y1) {
            return None;
        }
        Some(Decoder {
            codec: Some(codec),
            image: Some(image),
        })
    }

    /// `CJPX_Decoder::GetInfo`. All zero after `start_decode` failed, where
    /// the C++ must not be asked.
    pub fn get_info(&self) -> JpxImageInfo {
        let Some(image) = &self.image else {
            return JpxImageInfo::default();
        };
        let Some(comp) = image.comps.first() else {
            return JpxImageInfo::default();
        };
        JpxImageInfo {
            width: comp.w,
            height: comp.h,
            channels: image.comps.len() as u32,
            colorspace: image.color_space.into(),
        }
    }

    /// `CJPX_Decoder::StartDecode`: decodes the samples, and converts sYCC to
    /// RGB. To be called once.
    pub fn start_decode(&mut self) -> bool {
        self.image = self.decode_image();
        self.image.is_some()
    }

    /// The part of `StartDecode` that can fail.
    fn decode_image(&mut self) -> Option<Image> {
        let mut codec = self.codec.take()?;
        let mut image = self.image.take()?;
        let is_decoded = codec.set_decode_area(&mut image, [0; 4])
            && codec.decode(&mut image)
            && codec.end_decompress();
        if !is_decoded {
            return None;
        }

        let comps = &image.comps;
        if image.color_space != openjpeg::ColorSpace::Sycc
            && comps.len() == 3
            && comps[0].dx == comps[0].dy
            && comps[1].dx != 1
        {
            image.color_space = openjpeg::ColorSpace::Sycc;
        } else if comps.len() <= 2 {
            image.color_space = openjpeg::ColorSpace::Gray;
        }
        if image.color_space == openjpeg::ColorSpace::Sycc {
            color_sycc_to_rgb(&mut image);
        }

        // TODO(crbug.com/346606150): Investigate if it makes sense to use the
        // profile instead of discarding it.
        image.icc_profile = Vec::new();
        Some(image)
    }

    /// `CJPX_Decoder::Decode`: decodes into `dest_buf`, rows of `pitch`
    /// bytes.
    ///
    /// `swap_rgb` can only be set when an image's color space type contains
    /// at least 3 color components. Note that this `component_count` is not
    /// equivalent to `JpxImageInfo::channels`. The JpxImageInfo channels can
    /// contain extra information for rendering the image besides the color
    /// component information. Therefore the `JpxImageInfo::channels` must be
    /// no less than the component count.
    ///
    /// Example: If a JPX image's color space type is `Srgb`, the component
    /// count for this color space is 3, and the channel count of its
    /// `JpxImageInfo` can be 4. This is because the extra channel might
    /// contain extra information, such as the transparency level of the image.
    pub fn decode(
        &mut self,
        dest_buf: &mut [u8],
        pitch: u32,
        swap_rgb: bool,
        component_count: u32,
    ) -> bool {
        let Some(image) = &self.image else {
            return false;
        };
        let comps = &image.comps;
        // The C++ ends the process here.
        if component_count as usize > comps.len() || comps.is_empty() {
            return false;
        }
        let mut channel_count = component_count as usize;
        if channel_count == 3 && comps.len() == 4 {
            // When decoding for an ARGB image, include the alpha channel in the
            // channel count.
            channel_count = 4;
        }

        let (width, height) = (comps[0].w, comps[0].h);
        let calculated_pitch = i32::try_from(channel_count * 8)
            .ok()
            .zip(i32::try_from(width).ok())
            .and_then(|(bpp, width)| calculate_pitch32(bpp, width));
        if calculated_pitch.is_none_or(|calculated_pitch| pitch < calculated_pitch) {
            return false;
        }
        if swap_rgb && channel_count < 3 {
            return false;
        }

        // Currently only the color component data is used for rendering.
        // TODO(crbug.com/42270756): Make full use of the component information.
        let size = u64::from(height) * u64::from(pitch);
        let dest_buf = usize::try_from(size)
            .ok()
            .and_then(|size| dest_buf.get_mut(..size));
        let Some(dest_buf) = dest_buf else {
            return false;
        };
        dest_buf.fill(0xff);
        let is_same = |pair: &[ImageComponent]| {
            (pair[0].dx, pair[0].dy, pair[0].prec) == (pair[1].dx, pair[1].dy, pair[1].prec)
        };
        if !comps.windows(2).all(is_same) {
            return false;
        }
        if width == 0 {
            return true;
        }

        for (channel, comp) in comps.iter().enumerate().take(channel_count) {
            let Some(data) = &comp.data else {
                continue;
            };
            let place = match channel {
                0 if swap_rgb => 2,
                2 if swap_rgb => 0,
                _ => channel,
            };
            // The number of bits can be too large for these shifts in files
            // with a palette. As in the C++ on usual processors, only its
            // lowest five bits count then.
            let src_offset = if comp.sgnd {
                1i32.wrapping_shl(comp.prec.wrapping_sub(1))
            } else {
                0
            };
            let adjust = comp.prec as i32 - 8;
            let rows = dest_buf.chunks_exact_mut(pitch as usize);
            for (row, samples) in rows.zip(data.chunks_exact(width as usize)) {
                let pixels = row.iter_mut().skip(place).step_by(channel_count);
                let pixels = pixels.zip(samples.iter().map(|src| src.wrapping_add(src_offset)));
                if adjust < 0 {
                    for (pixel, src) in pixels {
                        *pixel = (src << -adjust) as u8;
                    }
                } else if adjust == 0 {
                    for (pixel, src) in pixels {
                        *pixel = src as u8;
                    }
                } else {
                    let adjust = adjust as u32;
                    for (pixel, src) in pixels {
                        let rounding = src.wrapping_shr(adjust - 1) % 2;
                        *pixel = (src.wrapping_shr(adjust) + rounding).clamp(0, 255) as u8;
                    }
                }
            }
        }
        true
    }

    /// `CJPX_Decoder::CanDecode1bpp`: true if `start_decode` succeeded for a
    /// 1-channel, 1-bit image.
    pub fn can_decode_1bpp(&self) -> bool {
        self.one_bit_component().is_some()
    }

    /// The component of a 1-channel, 1-bit image, with its samples.
    fn one_bit_component(&self) -> Option<(&ImageComponent, &[i32])> {
        let [comp] = self.image.as_ref()?.comps.as_slice() else {
            return None;
        };
        let data = comp.data.as_deref()?;
        (comp.prec == 1 && comp.w > 0 && comp.h > 0).then_some((comp, data))
    }

    /// `CJPX_Decoder::Decode1bpp`: decodes a 1-channel, 1-bit image into 1bpp
    /// MSB-first scanlines. Sets a bit when the sample is positive after
    /// offsetting signed samples. `pitch` must be at least the 32-bit-aligned
    /// scanline pitch.
    pub fn decode_1bpp(&self, dest_buf: &mut [u8], pitch: u32) -> bool {
        let Some((comp, data)) = self.one_bit_component() else {
            return false;
        };
        let calculated_pitch = i32::try_from(comp.w)
            .ok()
            .and_then(|width| calculate_pitch32(1, width));
        if calculated_pitch.is_none_or(|calculated_pitch| pitch < calculated_pitch) {
            return false;
        }
        let total_dest_size = u64::from(comp.h) * u64::from(pitch);
        let total_dest_size = usize::try_from(total_dest_size).ok();
        let Some(dest_buf) = total_dest_size.and_then(|size| dest_buf.get_mut(..size)) else {
            return false;
        };

        // Unsigned 1-bit samples are {0, 1}; signed are {-1, 0}.
        let zero_threshold = if comp.sgnd { -1 } else { 0 };
        let src_rows = data.chunks_exact(comp.w as usize);
        for (dest_row, src_row) in dest_buf.chunks_exact_mut(pitch as usize).zip(src_rows) {
            dest_row.fill(0);
            for (dest, samples) in dest_row.iter_mut().zip(src_row.chunks(8)) {
                for (col, sample) in samples.iter().enumerate() {
                    if *sample > zero_threshold {
                        *dest |= 0x80 >> col;
                    }
                }
            }
        }
        true
    }

    /// `CJPX_Decoder::GetComponentSizeForTesting`
    #[cfg(test)]
    fn get_component_size_for_testing(&self, index: usize) -> Option<(i32, i32)> {
        let comp = self.image.as_ref()?.comps.get(index)?;
        Some((i32::try_from(comp.w).ok()?, i32::try_from(comp.h).ok()?))
    }
}

/// The offset of the colour difference samples, and the largest value of a
/// sample (`upb`).
#[derive(Debug, Clone, Copy)]
struct SyccRange {
    offset: i32,
    upb: i32,
}

impl SyccRange {
    /// For a number of bits that is not zero. More than 31, which needs a
    /// palette, count modulo 32 as in the C++ on usual processors.
    fn new(prec: u32) -> SyccRange {
        SyccRange {
            offset: 1i32.wrapping_shl(prec.wrapping_sub(1)),
            upb: 1i32.wrapping_shl(prec).wrapping_sub(1),
        }
    }

    /// `sycc_to_rgb`
    fn to_rgb(self, y: i32, cb: i32, cr: i32) -> [i32; 3] {
        let cb = cb.wrapping_sub(self.offset) as f32;
        let cr = cr.wrapping_sub(self.offset) as f32;
        let clamp = |value: i32| value.max(0).min(self.upb);
        [
            clamp(y.wrapping_add((1.402f32 * cr) as i32)),
            clamp(y.wrapping_sub((0.344f32 * cb + 0.714f32 * cr) as i32)),
            clamp(y.wrapping_add((1.772f32 * cb) as i32)),
        ]
    }
}

/// Converts the components in place. The first one has a row for each of
/// `rows` rows; `chroma` gives the place in the others for a row and a column.
fn convert_sycc(
    comps: &mut [ImageComponent],
    range: SyccRange,
    chroma: impl Fn(usize, usize) -> usize,
) {
    let [y, cb, cr, ..] = comps else {
        return;
    };
    let (Some(luma), Some(cb_data), Some(cr_data)) = (&mut y.data, &cb.data, &cr.data) else {
        return;
    };
    if luma.is_empty() {
        return;
    }
    let mut green = Vec::with_capacity(luma.len());
    let mut blue = Vec::with_capacity(luma.len());
    for (row, samples) in luma.chunks_exact_mut(y.w as usize).enumerate() {
        for (col, sample) in samples.iter_mut().enumerate() {
            let at = chroma(row, col);
            // The sizes were checked.
            let cb = cb_data.get(at).copied().unwrap_or_default();
            let cr = cr_data.get(at).copied().unwrap_or_default();
            let [r, g, b] = range.to_rgb(*sample, cb, cr);
            *sample = r;
            green.push(g);
            blue.push(b);
        }
    }
    for (comp, data) in [(cb, green), (cr, blue)] {
        comp.data = Some(data);
        comp.w = y.w;
        comp.h = y.h;
        comp.dx = y.dx;
        comp.dy = y.dy;
    }
}

/// `sycc444_to_rgb`
fn sycc444_to_rgb(img: &mut Image) {
    let prec = img.comps[0].prec;
    // If we shift 31 we're going to go negative, then things go bad.
    if prec > 30 {
        return;
    }
    // Components with the same distance of samples have the same size, so the
    // smallest one that the C++ looks for is that of all.
    let size = (img.comps[0].w, img.comps[0].h);
    if img.comps[1..3].iter().any(|comp| (comp.w, comp.h) != size) {
        return;
    }
    let width = size.0 as usize;
    convert_sycc(&mut img.comps, SyccRange::new(prec), |row, col| {
        row * width + col
    });
}

/// `sycc420_422_size_is_valid`
fn sycc420_422_size_is_valid(comps: &[ImageComponent]) -> bool {
    comps[0].w != u32::MAX
        && comps[0].w.div_ceil(2) == comps[1].w
        && comps[1].w == comps[2].w
        && comps[1].h == comps[2].h
}

/// `sycc420_size_is_valid`
fn sycc420_size_is_valid(comps: &[ImageComponent]) -> bool {
    sycc420_422_size_is_valid(comps)
        && comps[0].h != u32::MAX
        && comps[0].h.div_ceil(2) == comps[1].h
}

/// `sycc420_to_rgb`. What the C++ does where `sycc420_must_extend_cbcr` is
/// true is left out: it never is for sizes that are valid.
fn sycc420_to_rgb(img: &mut Image) {
    let prec = img.comps[0].prec;
    if !sycc420_size_is_valid(&img.comps) || prec == 0 {
        return;
    }
    let width = img.comps[1].w as usize;
    convert_sycc(&mut img.comps, SyccRange::new(prec), |row, col| {
        row / 2 * width + col / 2
    });
}

/// `sycc422_size_is_valid`
fn sycc422_size_is_valid(comps: &[ImageComponent]) -> bool {
    sycc420_422_size_is_valid(comps) && comps[0].h == comps[1].h
}

/// `sycc422_to_rgb`
fn sycc422_to_rgb(img: &mut Image) {
    let prec = img.comps[0].prec;
    if !sycc422_size_is_valid(&img.comps) || prec == 0 || prec >= 32 {
        return;
    }
    let width = img.comps[1].w as usize;
    convert_sycc(&mut img.comps, SyccRange::new(prec), |row, col| {
        row * width + col / 2
    });
}

/// `color_sycc_to_rgb`: converts the image, and makes components of a lower
/// resolution as large as the first one. Other subsampling than 4:2:0 and
/// 4:2:2 is not supported and leaves the image as it is.
fn color_sycc_to_rgb(img: &mut Image) {
    if img.comps.len() < 3 {
        img.color_space = openjpeg::ColorSpace::Gray;
        return;
    }
    let distances = [0, 1, 2].map(|i| (img.comps[i].dx, img.comps[i].dy));
    match distances {
        // is_sycc420
        [(1, 1), (2, 2), (2, 2)] => sycc420_to_rgb(img),
        // is_sycc422
        [(1, 1), (2, 1), (2, 1)] => sycc422_to_rgb(img),
        // is_sycc444
        [(1, 1), (1, 1), (1, 1)] => sycc444_to_rgb(img),
        _ => return,
    }
    img.color_space = openjpeg::ColorSpace::Srgb;
}

#[cfg(test)]
mod tests;
