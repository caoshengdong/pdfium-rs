// Copyright 2026 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jpeg/jpegmodule.cpp, jpegmodule.h,
// libjpeg_scanline_decoder.cpp, libjpeg_scanline_decoder.h

//! `JpegModule`: the DCTDecode filter.
//!
//! PDFium decodes JPEG with libjpeg-turbo; here the decoding is done by the
//! `zune-jpeg` crate, driven the way `LibjpegScanlineDecoder` drives libjpeg:
//! the same search for the start of the image, the same repairs of a missing
//! end marker and of a known bad height, the same choice of output colours
//! from the Adobe marker and the filter's `ColorTransform`, the same reduced
//! sizes, the same row pitch. `JpegEncode` (Windows printing) is left out.
//!
//! # Where this differs from PDFium
//!
//! The rows were compared with those of PDFium's decoder on libjpeg-turbo
//! 3.2.2 (tests/resources/jpeg has the program and what it gave). For whole
//! files, baseline and progressive, grey, YCbCr, RGB, CMYK and YCCK, with
//! and without the colour transform, reduced or not, they are the same byte
//! for byte. What is not the same:
//!
//! * libjpeg decodes a baseline image a row of blocks at a time, as the rows
//!   are asked for. Here the whole image is decoded when the first row is
//!   asked for (`rewind`), and the rows are handed out from that. It costs
//!   the memory of the decoded image, and [`ScanlineDecoder::get_src_offset`]
//!   goes from the end of the header straight to its final value, where
//!   libjpeg's moves on with the rows.
//! * That final value is the end of the end-of-image marker, or the end of
//!   the data. libjpeg's can be 2 less (it has not always read the marker
//!   when the last row is out), and in damaged data it can be the place of
//!   something that looks like a marker.
//! * Data that is cut off: a baseline image comes out as from libjpeg, the
//!   missing part filled the same way; and where libjpeg, as PDFium has it
//!   read, gives up (a restart marker that is missing, or a progressive
//!   image that ends inside a marker segment), the private `CutOffInput` finds that
//!   out, and the rows stop or the decoder fails as PDFium's does. But a
//!   progressive image that ends inside a scan, which both decoders make a
//!   whole image of, does not come out with the same bytes.
//! * Data that is damaged otherwise is not looked at in that way, and the
//!   two decoders can make different things of it: other bytes, or a failure
//!   in one and rows in the other. A header that libjpeg reads and rejects
//!   only when decoding starts (a wrong Huffman table, say) is rejected here
//!   when the decoder is created.
//! * JPEG files with 2 components or more than 4, which libjpeg hands out as
//!   they are, with 12 bits per sample, or with arithmetic coding are not
//!   decoded.
//! * `zune-jpeg` stops at 100 scans of a progressive image; libjpeg has no
//!   limit.

use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;
use zune_jpeg::{JpegDecoder, JpegScale};

use crate::fx_codec::reverse_rgb_in_place;
use crate::scanlinedecoder::{ScanlineDecoder, ScanlineDecoderBase};

/// libjpeg's `JPEG_MAX_DIMENSION`.
const JPEG_MAX_DIMENSION: u32 = 65500;

/// libjpeg's `DCTSIZE`.
const DCTSIZE: u32 = 8;

/// `kKnownBadHeaderWithInvalidHeightByteOffsetStarts`
const KNOWN_BAD_HEADER_WITH_INVALID_HEIGHT_BYTE_OFFSET_STARTS: [usize; 2] = [94, 163];

/// `kSofMarkerByteOffset`
const SOF_MARKER_BYTE_OFFSET: usize = 5;

/// `JpegModule::ImageInfo`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageInfo {
    pub width: u32,
    pub height: u32,
    pub num_components: i32,
    pub bits_per_components: i32,
    /// Whether the file's colours are YCbCr or YCCK, which decoding turns
    /// into RGB or CMYK.
    pub color_transform: bool,
}

/// `JpegScanSOI`: the offset of the first start-of-image marker, 0 if there
/// is none.
fn jpeg_scan_soi(src_span: &[u8]) -> usize {
    src_span
        .windows(2)
        .position(|pair| pair == [0xff, 0xd8])
        .unwrap_or(0)
}

/// `ScaledJpegSize`: the output dimension libjpeg produces for `dim` when
/// decoding at 1/`scale_denom` scale.
fn scaled_jpeg_size(dim: u32, scale_denom: u32) -> u32 {
    dim.div_ceil(scale_denom)
}

/// libjpeg's `J_COLOR_SPACE`, as far as it is needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JColorSpace {
    Unknown,
    Grayscale,
    Rgb,
    YCbCr,
    Cmyk,
    Ycck,
}

/// What of `jpeg_decompress_struct` PDFium looks at after
/// `jpeg_read_header`.
#[derive(Debug, Clone, Copy)]
struct Header {
    image_width: u32,
    image_height: u32,
    num_components: i32,
    data_precision: i32,
    jpeg_color_space: JColorSpace,
    saw_adobe_marker: bool,
    max_h_samp_factor: u32,
    max_v_samp_factor: u32,
    /// The bytes read: up to the end of the header of the first scan.
    bytes_read: u32,
}

/// Why `jpeg_read_header` failed.
enum HeaderError {
    /// `JERR_IMAGE_TOO_BIG`, with the size the frame header gives.
    ImageTooBig {
        image_width: u32,
        image_height: u32,
    },
    Other,
}

/// A component of the frame: its identifier and its sampling factors.
#[derive(Debug, Default, Clone, Copy)]
struct FrameComponent {
    id: u8,
    h_samp_factor: u32,
    v_samp_factor: u32,
}

/// What a walk over the markers before the first scan finds, of the things
/// `zune-jpeg` does not tell.
#[derive(Debug, Default, Clone, Copy)]
struct MarkerScan {
    /// An APP14 segment of at least 12 bytes that starts with "Adobe".
    saw_adobe_marker: bool,
    /// The first frame header was found.
    saw_sof: bool,
    progressive_mode: bool,
    image_width: u32,
    image_height: u32,
    max_h_samp_factor: u32,
    max_v_samp_factor: u32,
    /// The first four components of the frame.
    components: [FrameComponent; 4],
    num_components: usize,
    restart_interval: u32,
    /// The first scan: where its header starts (after the marker).
    sos: Option<usize>,
}

/// libjpeg's `next_marker`: skips to an 0xff, skips any more of them, and
/// takes the byte after as the marker unless it is a stuffed zero. Returns
/// the marker and the position after it, `None` if the data ends first.
fn next_marker(src_span: &[u8], mut pos: usize) -> Option<(u8, usize)> {
    loop {
        while *src_span.get(pos)? != 0xff {
            pos += 1;
        }
        while *src_span.get(pos)? == 0xff {
            pos += 1;
        }
        let marker = src_span[pos];
        pos += 1;
        if marker != 0 {
            return Some((marker, pos));
        }
    }
}

/// Whether a marker stands alone: RSTn, SOI, EOI and TEM.
fn is_parameterless(marker: u8) -> bool {
    matches!(marker, 0xd0..=0xd9 | 0x01)
}

/// The parameters of the marker segment at `pos`, where its length is, and
/// the position after the segment. `None` if the data ends inside it.
fn marker_segment(src_span: &[u8], pos: usize) -> Option<(&[u8], usize)> {
    let length = src_span.get(pos..pos + 2)?;
    let length = usize::from(u16::from_be_bytes([length[0], length[1]]));
    if length < 2 {
        return None;
    }
    Some((src_span.get(pos + 2..pos + length)?, pos + length))
}

/// Walks the marker segments from the start of the image to the first scan.
fn scan_markers(src_span: &[u8]) -> MarkerScan {
    let mut scan = MarkerScan {
        max_h_samp_factor: 1,
        max_v_samp_factor: 1,
        ..MarkerScan::default()
    };
    let mut pos = 2usize;
    loop {
        let Some((marker, after)) = next_marker(src_span, pos) else {
            return scan;
        };
        pos = after;
        match marker {
            // EOI.
            0xd9 => return scan,
            // SOS.
            0xda => {
                scan.sos = Some(pos);
                return scan;
            }
            _ if is_parameterless(marker) => continue,
            _ => {}
        }
        let Some((body, after)) = marker_segment(src_span, pos) else {
            return scan;
        };
        pos = after;
        match marker {
            // SOF0 to SOF15, without DHT (0xc4), JPG (0xc8) and DAC (0xcc).
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) && !scan.saw_sof => {
                if body.len() < 6 {
                    return scan;
                }
                scan.saw_sof = true;
                scan.progressive_mode = matches!(marker, 0xc2 | 0xca);
                scan.image_height = u32::from(u16::from_be_bytes([body[1], body[2]]));
                scan.image_width = u32::from(u16::from_be_bytes([body[3], body[4]]));
                for component in body[6..]
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .take(usize::from(body[5]))
                {
                    let component = FrameComponent {
                        id: component[0],
                        h_samp_factor: u32::from(component[1] >> 4),
                        v_samp_factor: u32::from(component[1] & 15),
                    };
                    scan.max_h_samp_factor = scan.max_h_samp_factor.max(component.h_samp_factor);
                    scan.max_v_samp_factor = scan.max_v_samp_factor.max(component.v_samp_factor);
                    if let Some(slot) = scan.components.get_mut(scan.num_components) {
                        *slot = component;
                    }
                    scan.num_components += 1;
                }
            }
            // DRI.
            0xdd if body.len() == 2 => {
                scan.restart_interval = u32::from(u16::from_be_bytes([body[0], body[1]]));
            }
            // APP14: libjpeg's `examine_app14`.
            0xee if body.len() >= 12 && body.starts_with(b"Adobe") => {
                scan.saw_adobe_marker = true;
            }
            _ => {}
        }
    }
}

/// What libjpeg, reading as PDFium has it read (it may not wait for more
/// data, and it may not look for the next restart marker when one is
/// missing), gets out of data whose end was cut off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CutOffInput {
    /// Nothing that `zune-jpeg` would not see as well.
    AsDecoded,
    /// `jpeg_start_decompress` fails: the image has more than one scan, all
    /// of which are read before the first row, and the data ends inside a
    /// marker segment or at a missing restart marker.
    StartFails,
    /// `jpeg_read_scanlines` stops giving rows after this many: the image
    /// has one scan, and a restart marker is missing.
    Rows(usize),
}

impl MarkerScan {
    /// The number of coding units in a row of a scan with the components
    /// `scan_components` (their identifiers), and the number of such rows
    /// that make one row of coding units of the whole image.
    fn scan_geometry(&self, scan_components: &[u8]) -> Option<(u64, u64)> {
        let h_size = u64::from(self.max_h_samp_factor * DCTSIZE);
        if let [id] = scan_components
            && self.num_components > 1
        {
            let component = self
                .components
                .iter()
                .take(self.num_components)
                .find(|c| c.id == *id)?;
            let width_in_blocks =
                (u64::from(self.image_width) * u64::from(component.h_samp_factor)).div_ceil(h_size);
            return Some((width_in_blocks, u64::from(component.v_samp_factor)));
        }
        if self.num_components == 1 {
            let component = self.components[0];
            let width_in_blocks =
                (u64::from(self.image_width) * u64::from(component.h_samp_factor)).div_ceil(h_size);
            return Some((width_in_blocks, u64::from(component.v_samp_factor)));
        }
        Some((u64::from(self.image_width).div_ceil(h_size), 1))
    }

    /// Goes through the data of a scan that starts at `pos`, as far as its
    /// restart markers are the expected ones. `Ok` is the position of the
    /// marker that ends the scan; `Err` is the number of coding units before
    /// the restart marker that is missing.
    fn scan_data(
        &self,
        src_span: &[u8],
        mut pos: usize,
        restart_interval: u32,
        units_in_scan: u64,
    ) -> Result<usize, u64> {
        let mut restarts_left = if restart_interval == 0 {
            0
        } else {
            units_in_scan
                .div_ceil(u64::from(restart_interval))
                .saturating_sub(1)
        };
        let mut restarts_seen: u64 = 0;
        loop {
            let found = next_marker(src_span, pos);
            if restarts_left == 0 {
                // Any marker ends the data of the last interval; so does the
                // end of the data, which the caller finds out next.
                return Ok(found.map_or(src_span.len(), |(_, after)| after - 2));
            }
            let expected = 0xd0 + (restarts_seen % 8) as u8;
            match found {
                Some((marker, after)) if marker == expected => {
                    restarts_seen += 1;
                    restarts_left -= 1;
                    pos = after;
                }
                _ => return Err((restarts_seen + 1) * u64::from(restart_interval)),
            }
        }
    }

    /// The components of the scan whose header's parameters are `body`.
    fn scan_components(body: &[u8]) -> Option<&[u8]> {
        let count = usize::from(*body.first()?);
        body.get(1..1 + count * 2)
    }

    /// See [`CutOffInput`]. `scale_denom` is the reduction the rows are
    /// decoded with.
    fn cut_off_input(&self, src_span: &[u8], scale_denom: u32) -> CutOffInput {
        let Some(sos) = self.sos else {
            return CutOffInput::AsDecoded;
        };
        let Some((body, mut pos)) = marker_segment(src_span, sos) else {
            return CutOffInput::AsDecoded;
        };
        let Some(components) = Self::scan_components(body) else {
            return CutOffInput::AsDecoded;
        };
        let mut ids = [0u8; 4];
        let mut count = 0;
        for (slot, pair) in ids.iter_mut().zip(components.as_chunks::<2>().0) {
            *slot = pair[0];
            count += 1;
        }
        let v_size = u64::from(self.max_v_samp_factor * DCTSIZE);
        let total_imcu_rows = u64::from(self.image_height).div_ceil(v_size);

        // libjpeg's `has_multiple_scans`.
        let has_multiple_scans = count < self.num_components || self.progressive_mode;
        if !has_multiple_scans {
            if self.restart_interval == 0 {
                return CutOffInput::AsDecoded;
            }
            let Some((units_per_row, rows_per_imcu_row)) = self.scan_geometry(&ids[..count]) else {
                return CutOffInput::AsDecoded;
            };
            if units_per_row == 0 || rows_per_imcu_row == 0 {
                return CutOffInput::AsDecoded;
            }
            let units_in_scan = units_per_row * rows_per_imcu_row * total_imcu_rows;
            let Err(units) = self.scan_data(src_span, pos, self.restart_interval, units_in_scan)
            else {
                return CutOffInput::AsDecoded;
            };
            // The rows of coding units that are whole before the one that
            // cannot be decoded.
            let imcu_rows = units / units_per_row / rows_per_imcu_row;
            if imcu_rows >= total_imcu_rows {
                return CutOffInput::AsDecoded;
            }
            // What the upsampling makes of them: with libjpeg's "fancy"
            // upsampling of components that have half the rows, the last
            // rows of a row of coding units wait for the next one.
            let scaled_size = u64::from(DCTSIZE / scale_denom);
            let max_v = u64::from(self.max_v_samp_factor);
            let max_h = u64::from(self.max_h_samp_factor);
            let need_context_rows = scaled_size > 1
                && self
                    .components
                    .iter()
                    .take(self.num_components)
                    .any(|component| {
                        let h = u64::from(component.h_samp_factor);
                        let v = u64::from(component.v_samp_factor);
                        if h == 0 || v == 0 || max_v != v * 2 {
                            return false;
                        }
                        let downsampled_width = (u64::from(self.image_width) * h * scaled_size)
                            .div_ceil(max_h * u64::from(DCTSIZE));
                        (max_h == h * 2 && downsampled_width > 2) || max_h == h
                    });
            let mut row_groups = imcu_rows * scaled_size;
            if need_context_rows {
                row_groups = row_groups.saturating_sub(1);
            }
            return CutOffInput::Rows(usize::try_from(row_groups * max_v).unwrap_or(usize::MAX));
        }

        // More than one scan: `jpeg_start_decompress` reads them all.
        let mut restart_interval = self.restart_interval;
        let mut scan_ids = ids;
        let mut scan_count = count;
        loop {
            let Some((units_per_row, rows_per_imcu_row)) =
                self.scan_geometry(&scan_ids[..scan_count])
            else {
                return CutOffInput::AsDecoded;
            };
            let units_in_scan = units_per_row * rows_per_imcu_row * total_imcu_rows;
            match self.scan_data(src_span, pos, restart_interval, units_in_scan) {
                Ok(end) => pos = end,
                Err(_) => return CutOffInput::StartFails,
            }
            // The markers up to the next scan.
            loop {
                let Some((marker, after)) = next_marker(src_span, pos) else {
                    return CutOffInput::StartFails;
                };
                pos = after;
                if marker == 0xd9 {
                    return CutOffInput::AsDecoded;
                }
                if is_parameterless(marker) {
                    continue;
                }
                let Some((body, after)) = marker_segment(src_span, pos) else {
                    return CutOffInput::StartFails;
                };
                pos = after;
                match marker {
                    0xdd if body.len() == 2 => {
                        restart_interval = u32::from(u16::from_be_bytes([body[0], body[1]]));
                    }
                    0xda => {
                        let Some(components) = Self::scan_components(body) else {
                            return CutOffInput::AsDecoded;
                        };
                        scan_count = 0;
                        for (slot, pair) in scan_ids.iter_mut().zip(components.as_chunks::<2>().0) {
                            *slot = pair[0];
                            scan_count += 1;
                        }
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
}

/// The options every use of `zune-jpeg` here starts from: libjpeg's limit on
/// the size of an image instead of the crate's own.
fn decoder_options() -> DecoderOptions {
    DecoderOptions::default()
        .set_max_width(JPEG_MAX_DIMENSION as usize)
        .set_max_height(JPEG_MAX_DIMENSION as usize)
}

/// `jpeg_read_header`: reads the markers up to the first scan. `src_span`
/// starts at the start-of-image marker.
fn read_header(src_span: &[u8]) -> Result<Header, HeaderError> {
    let scan = scan_markers(src_span);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(src_span), decoder_options());
    if decoder.decode_headers().is_err() {
        if scan.saw_sof
            && (scan.image_width > JPEG_MAX_DIMENSION || scan.image_height > JPEG_MAX_DIMENSION)
        {
            return Err(HeaderError::ImageTooBig {
                image_width: scan.image_width,
                image_height: scan.image_height,
            });
        }
        return Err(HeaderError::Other);
    }
    let (Some(info), Some(input_colorspace)) = (decoder.info(), decoder.input_colorspace()) else {
        return Err(HeaderError::Other);
    };
    if info.width == 0 || info.height == 0 {
        return Err(HeaderError::Other);
    }
    // libjpeg's `default_decompress_parms`, which `zune-jpeg` follows for 1,
    // 3 and 4 components.
    let jpeg_color_space = match (info.components, input_colorspace) {
        (1, _) => JColorSpace::Grayscale,
        (3, ColorSpace::RGB) => JColorSpace::Rgb,
        (3, _) => JColorSpace::YCbCr,
        (4, ColorSpace::YCCK) => JColorSpace::Ycck,
        (4, _) => JColorSpace::Cmyk,
        _ => JColorSpace::Unknown,
    };
    let bytes_read = decoder
        .inner_reader()
        .position()
        .ok()
        .and_then(|position| u32::try_from(position).ok())
        .ok_or(HeaderError::Other)?;
    Ok(Header {
        image_width: u32::from(info.width),
        image_height: u32::from(info.height),
        num_components: i32::from(info.components),
        data_precision: i32::from(info.pixel_density),
        jpeg_color_space,
        saw_adobe_marker: scan.saw_adobe_marker,
        max_h_samp_factor: scan.max_h_samp_factor,
        max_v_samp_factor: scan.max_v_samp_factor,
        bytes_read,
    })
}

/// `LibjpegScanlineDecoder`
struct JpegScanlineDecoder<S> {
    base: ScanlineDecoderBase,
    src: S,
    /// Where `JpegScanSOI` found the image to start in `src`.
    soi_offset: usize,
    /// A changed copy of the data from `soi_offset` on, if it had to be
    /// repaired; empty otherwise.
    corrected_src_data: Vec<u8>,
    /// The data did not end with an end-of-image marker.
    trailer_patched: bool,
    scanline_buf: Vec<u8>,
    /// The colours to ask the decoder for.
    out_color_space: ColorSpace,
    scale_denom: u32,
    /// The decoded image, rows of `row_bytes` bytes, once `rewind` has
    /// decoded it.
    image: Vec<u8>,
    row_bytes: usize,
    /// The rows of `image` that libjpeg would have handed out.
    rows_decoded: usize,
    next_row: usize,
    decoded: bool,
    started: bool,
    failed: bool,
    src_offset: u32,
}

/// `LibjpegScanlineDecoder::HasKnownBadHeaderWithInvalidHeight`
fn has_known_bad_header_with_invalid_height(
    src_span: &[u8],
    error: &HeaderError,
    orig_width: u32,
    orig_height: u32,
    dimension_offset: usize,
) -> bool {
    // Perform lots of possibly redundant checks to make sure this has no false
    // positives.
    let HeaderError::ImageTooBig {
        image_width,
        image_height,
    } = *error
    else {
        return false;
    };
    let dimension_checks = image_width < JPEG_MAX_DIMENSION
        && image_height == 0xffff
        && orig_width > 0
        && orig_width <= JPEG_MAX_DIMENSION
        && orig_height > 0
        && orig_height <= JPEG_MAX_DIMENSION;
    if !dimension_checks {
        return false;
    }

    if src_span.len() <= dimension_offset + 3 {
        return false;
    }

    // `IsSofSegment`
    let marker_offset = dimension_offset - SOF_MARKER_BYTE_OFFSET;
    if !(src_span[marker_offset] == 0xff && (0xc0..=0xcf).contains(&src_span[marker_offset + 1])) {
        return false;
    }

    let header_dimensions = &src_span[dimension_offset..];
    let expected_width_byte1 = ((orig_width >> 8) & 0xff) as u8;
    let expected_width_byte2 = (orig_width & 0xff) as u8;
    // Height high byte, height low byte, width high byte, width low byte.
    header_dimensions[0] == 0xff
        && header_dimensions[1] == 0xff
        && header_dimensions[2] == expected_width_byte1
        && header_dimensions[3] == expected_width_byte2
}

impl<S: AsRef<[u8]>> JpegScanlineDecoder<S> {
    /// `LibjpegScanlineDecoder::CreateImpl` and `InitDecode`
    fn create(
        src: S,
        width: u32,
        height: u32,
        n_comps: i32,
        color_transform: bool,
        scale_denom: u32,
        prefer_bgr_output: bool,
    ) -> Option<Self> {
        // Only power-of-two scalings up to 1/8 are supported. The C++ has a
        // `DCHECK` here.
        if !matches!(scale_denom, 1 | 2 | 4 | 8) {
            return None;
        }
        let soi_offset = jpeg_scan_soi(src.as_ref());
        let src_span = &src.as_ref()[soi_offset..];
        if src_span.len() < 2 {
            return None;
        }

        // `PatchUpTrailer`
        let mut corrected_src_data = Vec::new();
        if src_span[src_span.len() - 2..] != [0xff, 0xd9] {
            corrected_src_data.try_reserve_exact(src_span.len()).ok()?;
            corrected_src_data.extend_from_slice(src_span);
            let len = corrected_src_data.len();
            corrected_src_data[len - 2] = 0xff;
            corrected_src_data[len - 1] = 0xd9;
        }
        let trailer_patched = !corrected_src_data.is_empty();

        // `InitDecode`, accepting the known bad header.
        let read = |corrected: &[u8]| {
            read_header(if corrected.is_empty() {
                src_span
            } else {
                corrected
            })
        };
        let header = match read(&corrected_src_data) {
            Ok(header) => header,
            Err(error) => {
                let current: &[u8] = if corrected_src_data.is_empty() {
                    src_span
                } else {
                    &corrected_src_data
                };
                let known_bad_header_offset =
                    KNOWN_BAD_HEADER_WITH_INVALID_HEIGHT_BYTE_OFFSET_STARTS
                        .into_iter()
                        .find(|offset| {
                            has_known_bad_header_with_invalid_height(
                                current, &error, width, height, *offset,
                            )
                        })?;
                // `PatchUpKnownBadHeaderWithInvalidHeight`
                if corrected_src_data.is_empty() {
                    corrected_src_data.try_reserve_exact(src_span.len()).ok()?;
                    corrected_src_data.extend_from_slice(src_span);
                }
                corrected_src_data[known_bad_header_offset] = ((height >> 8) & 0xff) as u8;
                corrected_src_data[known_bad_header_offset + 1] = (height & 0xff) as u8;
                read(&corrected_src_data).ok()?
            }
        };

        let jpeg_transform = color_transform || header.saw_adobe_marker;

        // libjpeg's choice of `out_color_space`, and PDFium's change to it.
        let out_color_space = match header.jpeg_color_space {
            JColorSpace::Grayscale => ColorSpace::Luma,
            JColorSpace::Rgb => ColorSpace::RGB,
            JColorSpace::YCbCr if jpeg_transform => ColorSpace::RGB,
            JColorSpace::YCbCr => ColorSpace::YCbCr,
            JColorSpace::Cmyk | JColorSpace::Ycck => ColorSpace::CMYK,
            // libjpeg hands such components out as they are.
            JColorSpace::Unknown => return None,
        };
        if header.data_precision != 8 {
            return None;
        }

        // When the caller asked for BGR scanlines and the output would
        // otherwise be plain 3-component RGB, the rows come out in that
        // order. Not when the output is anything else (grayscale, CMYK, or
        // the YCbCr handed out as it is).
        let scanlines_are_bgr =
            prefer_bgr_output && header.num_components == 3 && out_color_space == ColorSpace::RGB;

        let orig_width = header.image_width;
        let orig_height = header.image_height;

        // Only decode at reduced size when there are no padded edge blocks in
        // any component, which makes the result exact regardless of the
        // encoder. See https://crbug.com/890745 and
        // https://github.com/libjpeg-turbo/libjpeg-turbo/issues/297.
        let mut scale_denom = scale_denom;
        if orig_width % (header.max_h_samp_factor * DCTSIZE) != 0
            || orig_height % (header.max_v_samp_factor * DCTSIZE) != 0
        {
            scale_denom = 1;
        }

        let output_width = scaled_jpeg_size(orig_width, scale_denom);
        let output_height = scaled_jpeg_size(orig_height, scale_denom);

        if header.num_components < n_comps {
            return None;
        }

        if header.image_width < width {
            return None;
        }

        // `CalcPitch`
        let pitch = (output_width * header.num_components as u32).div_ceil(4) * 4;
        let mut scanline_buf = Vec::new();
        scanline_buf.try_reserve_exact(pitch as usize).ok()?;
        scanline_buf.resize(pitch as usize, 0);

        let mut base = ScanlineDecoderBase::new(
            orig_width as i32,
            orig_height as i32,
            output_width as i32,
            output_height as i32,
            header.num_components,
            8,
            pitch,
        );
        base.scanlines_are_bgr = scanlines_are_bgr;
        Some(Self {
            base,
            src,
            soi_offset,
            corrected_src_data,
            trailer_patched,
            scanline_buf,
            out_color_space,
            scale_denom,
            image: Vec::new(),
            row_bytes: 0,
            rows_decoded: 0,
            next_row: 0,
            decoded: false,
            started: false,
            failed: false,
            src_offset: header.bytes_read,
        })
    }

    /// The data the decoder reads: from the start-of-image marker on, with
    /// the repairs.
    fn src_span(&self) -> &[u8] {
        if self.corrected_src_data.is_empty() {
            &self.src.as_ref()[self.soi_offset..]
        } else {
            &self.corrected_src_data
        }
    }

    /// Decodes the image: what `jpeg_start_decompress` and all the
    /// `jpeg_read_scanlines` do together. Returns the rows and how many of
    /// them are good, or `None` where `jpeg_start_decompress` fails.
    fn decode(&mut self) -> Option<(Vec<u8>, usize)> {
        let output_width = usize::try_from(self.base.output_width).ok()?;
        let output_height = usize::try_from(self.base.output_height).ok()?;
        let scale = match self.scale_denom {
            2 => Some(JpegScale::Half),
            4 => Some(JpegScale::Quarter),
            8 => Some(JpegScale::Eighth),
            _ => None,
        };
        // What libjpeg would not get out of data that was cut off, though
        // `zune-jpeg` does.
        let cut_off_input = if self.trailer_patched {
            scan_markers(self.src_span()).cut_off_input(self.src_span(), self.scale_denom)
        } else {
            CutOffInput::AsDecoded
        };
        if cut_off_input == CutOffInput::StartFails {
            return None;
        }

        let options = decoder_options()
            .jpeg_set_out_colorspace(self.out_color_space)
            .jpeg_set_scale(scale);
        let mut decoder = JpegDecoder::new_with_options(ZCursor::new(self.src_span()), options);
        decoder.decode_headers().ok()?;

        // Ensure the decoder does not produce other rows than the ones
        // announced.
        let dimensions = match scale {
            Some(scale) => decoder.scaled_dimensions(scale)?,
            None => {
                let info = decoder.info()?;
                (usize::from(info.width), usize::from(info.height))
            }
        };
        if dimensions != (output_width, output_height) {
            return None;
        }
        let row_bytes = output_width.checked_mul(self.out_color_space.num_components())?;
        if row_bytes > self.scanline_buf.len() {
            return None;
        }

        let size = row_bytes.checked_mul(output_height)?;
        let mut image = Vec::new();
        image.try_reserve_exact(size).ok()?;
        image.resize(size, 0);
        let mut rows = match decoder.decode_into(&mut image) {
            Ok(()) => output_height,
            Err(_) => decoder.decoded_scanlines().unwrap_or(0).min(output_height),
        };
        let decoded_nothing = rows == 0;
        if let CutOffInput::Rows(limit) = cut_off_input {
            rows = rows.min(limit);
        }
        if let Some(position) = decoder
            .inner_reader()
            .position()
            .ok()
            .and_then(|position| u32::try_from(position).ok())
        {
            self.src_offset = position;
        }
        if decoded_nothing {
            return None;
        }
        self.row_bytes = row_bytes;
        Some((image, rows))
    }
}

impl<S: AsRef<[u8]>> ScanlineDecoder for JpegScanlineDecoder<S> {
    fn base(&self) -> &ScanlineDecoderBase {
        &self.base
    }

    fn base_mut(&mut self) -> &mut ScanlineDecoderBase {
        &mut self.base
    }

    /// `LibjpegScanlineDecoder::Rewind`
    fn rewind(&mut self) -> bool {
        if self.failed {
            return false;
        }

        if !self.decoded {
            self.decoded = true;
            match self.decode() {
                Some((image, rows)) => {
                    self.image = image;
                    self.rows_decoded = rows;
                }
                None => {
                    self.started = false;
                    self.failed = true;
                    return false;
                }
            }
        }

        self.next_row = 0;
        self.started = true;
        true
    }

    /// `LibjpegScanlineDecoder::GetNextLine`
    fn get_next_line(&mut self) -> bool {
        if !self.started {
            return false;
        }
        if self.next_row >= self.rows_decoded {
            return false;
        }
        let start = self.next_row * self.row_bytes;
        let Some(row) = self.image.get(start..start + self.row_bytes) else {
            return false;
        };
        self.scanline_buf[..self.row_bytes].copy_from_slice(row);
        if self.base.scanlines_are_bgr {
            let pixels = self.row_bytes / 3;
            reverse_rgb_in_place(&mut self.scanline_buf, pixels);
        }
        self.next_row += 1;
        true
    }

    fn line(&self) -> &[u8] {
        &self.scanline_buf
    }

    /// `LibjpegScanlineDecoder::GetSrcOffset`
    fn get_src_offset(&mut self) -> u32 {
        self.src_offset
    }
}

/// `JpegModule::CreateDecoder`: a row decoder for a JPEG image.
///
/// `width` and `height` are what the PDF says the image is; the decoder's own
/// are the file's. `n_comps` is the least number of components the file must
/// have. `color_transform` is the filter's `/ColorTransform`: whether a file
/// of three components that does not say so itself is YCbCr, to be turned
/// into RGB; an Adobe marker in the file overrides a `false`. A file of four
/// components always comes out as CMYK, YCCK being converted.
///
/// `scale_denom` asks for the image at 1/`scale_denom` of its size. It must
/// be 1, 2, 4 or 8, and it is only followed if the image's width and height
/// are whole numbers of its coding units; the decoder's `get_width` and
/// `get_height` say what came of it.
///
/// `prefer_bgr_output` asks for rows with red and blue exchanged. It is
/// followed only when the rows would otherwise be RGB;
/// [`ScanlineDecoder::scanlines_are_bgr`] says whether it was.
///
/// `src_span` may own the data or borrow it. The image is looked for from
/// the first start-of-image marker in it; [`ScanlineDecoder::get_src_offset`]
/// counts from there, as in PDFium, and not from the start of `src_span`.
///
/// `None` if the header cannot be read, the file has fewer components than
/// `n_comps`, or it is narrower than `width`.
///
/// # Damaged data
///
/// As in PDFium, data that does not end with an end-of-image marker gets one
/// in place of its last two bytes, and a height of 0xffff at one of two known
/// places in the file is replaced by `height`. The decoder gives as many
/// rows as there are; after the last one `get_scanline` returns an empty
/// row. See the module for how far this is PDFium's behaviour.
pub fn create_decoder<'a, S: AsRef<[u8]> + 'a>(
    src_span: S,
    width: u32,
    height: u32,
    n_comps: i32,
    color_transform: bool,
    scale_denom: u32,
    prefer_bgr_output: bool,
) -> Option<Box<dyn ScanlineDecoder + 'a>> {
    let decoder = JpegScanlineDecoder::create(
        src_span,
        width,
        height,
        n_comps,
        color_transform,
        scale_denom,
        prefer_bgr_output,
    )?;
    Some(Box::new(decoder))
}

/// `JpegModule::LoadInfo`: the size and the kind of a JPEG image, from its
/// header. `None` if the header cannot be read.
pub fn load_info(src_span: &[u8]) -> Option<ImageInfo> {
    let src_span = &src_span[jpeg_scan_soi(src_span)..];
    let header = read_header(src_span).ok()?;
    Some(ImageInfo {
        width: header.image_width,
        height: header.image_height,
        num_components: header.num_components,
        color_transform: matches!(
            header.jpeg_color_space,
            JColorSpace::YCbCr | JColorSpace::Ycck
        ),
        bits_per_components: header.data_precision,
    })
}

#[cfg(test)]
mod tests;
