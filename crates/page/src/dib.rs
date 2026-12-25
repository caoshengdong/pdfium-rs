// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_dib.cpp, cpdf_dib.h

//! `CPDF_DIB`: the image of a PDF image stream as a bitmap.
//!
//! A [`Dib`] is a [`DIBBase`] whose lines are decoded and converted when they
//! are asked for. What it gives:
//!
//! * an image mask is `Mask1bpp`;
//! * an image of one bit per pixel is `Rgb1bpp`, one of up to 8 bits is
//!   `Rgb8bpp`, both with a palette where the bits are not plain grey;
//! * any other is `Bgr`;
//! * and one with a colour key mask (an array as /Mask) is `Bgra`.
//!
//! The /SMask, or the stream that is the /Mask, is a `Dib` of its own, which
//! [`Dib::detach_mask`] hands out.
//!
//! # What differs from the original
//!
//! * Nothing pauses. `StartLoadDIBBase` followed by `ContinueLoadDIBBase`
//!   until it is done are [`Dib::load_dib_base`]. The two steps are still
//!   there, because what a failure of the second one means depends on which
//!   image it was in; see `continue_load_dib_base`.
//! * `Load`, after which the caller of the original has to go on with a
//!   JBIG2 image itself, is [`Dib::load`], which goes on.
//! * A refusal says why ([`DibError`]) where the original returns false.
//! * Where the original stops the program (a line that is shorter than it
//!   should be), the bytes that are not there are 0.

use std::cell::{Ref, RefCell};
use std::ops::Range;
use std::rc::{Rc, Weak};

use fxcodec::fx_codec::reverse_rgb;
use fxcodec::icc::IccTransform;
use fxcodec::jpx::{ColorSpaceOption, Decoder as JpxDecoder};
use fxcodec::{ScanlineDecoder, basic, jpeg};
use fxcrt::Size;
use fxcrt::system::fxsys_roundf;
use fxge::calculate_pitch::{calculate_pitch8, calculate_pitch32};
use fxge::dib::{
    DIBBase, DIBitmap, DibFormat, DibSpan, PaletteSpan, RgbStruct, Scanline, argb_encode, fxargb_b,
    fxargb_g, fxargb_r,
};
use fxge::pause::PauseIndicator;
use jbig2::{DocumentContext, FxCodecStatus, Jbig2Context, Jbig2Decoder};
use parser::decode::{create_fax_decoder, create_flate_decoder, get_decoder_array};
use parser::utility::read_array_elements_to_vector;
use parser::{Dictionary, Document, Name, Number, Stream, StreamAcc};

use crate::colorspace::{ColorSpace, Family};
use crate::docpagedata::DocPageData;
use crate::image::{is_valid_jpeg_bits_per_component, is_valid_jpeg_component};
use crate::jpx_decode_conversion::JpxDecodeConversion;
use crate::util::clamp;

/// `DIB_COMP_DATA`: how the samples of a component are read.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct CompData {
    decode_min: f32,
    decode_step: f32,
    color_key_min: u32,
    color_key_max: u32,
}

/// `kHugeImageSize`: an image whose lines take this many bytes is not kept
/// decoded.
pub const HUGE_IMAGE_SIZE: usize = 60000000;

/// Why an image cannot be loaded. PDFium only says that it cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DibError {
    /// /Width or /Height is not in 1..=131071.
    Dimension,
    /// /Filter is of the wrong type or cannot be applied.
    Filter,
    /// /BitsPerComponent is not a number of bits an image can have.
    BitsPerComponent,
    /// /ColorSpace cannot be loaded, or is a Pattern space.
    ColorSpace,
    /// There is no data.
    NoData,
    /// The size of the image is out of range.
    TooLarge,
    /// The decoder of the filter refuses the data or the parameters.
    Decoder,
    /// The header of the JPEG data does not fit the colour space.
    JpegComponents,
    /// The rows that the filter gives are shorter than the image needs.
    ShortRows,
    /// The JPEG 2000 data cannot be decoded.
    Jpx,
    /// The JBIG2 data cannot be decoded.
    Jbig2,
    /// The mask was left for the second step, and failed there.
    Mask,
}

impl std::fmt::Display for DibError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            DibError::Dimension => "bad width or height",
            DibError::Filter => "bad filter",
            DibError::BitsPerComponent => "bad bits per component",
            DibError::ColorSpace => "bad color space",
            DibError::NoData => "no data",
            DibError::TooLarge => "too large",
            DibError::Decoder => "the decoder refuses it",
            DibError::JpegComponents => "JPEG components do not fit",
            DibError::ShortRows => "rows too short",
            DibError::Jpx => "JPEG 2000 not decoded",
            DibError::Jbig2 => "JBIG2 not decoded",
            DibError::Mask => "mask not decoded",
        })
    }
}

impl std::error::Error for DibError {}

/// `CPDF_DIB::LoadState`, without `kFail`, which is a [`DibError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoadState {
    Success,
    Continue,
}

/// `CPDF_DIB::JpxSMaskInlineData`
#[derive(Debug, Default)]
struct JpxSMaskInlineData {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

/// The data of a stream, as what a decoder owns.
struct AccData(Rc<StreamAcc>);

impl AsRef<[u8]> for AccData {
    fn as_ref(&self) -> &[u8] {
        self.0.get_span()
    }
}

/// What `GetScanline` changes: the decoder and the `mutable` buffers.
#[derive(Default)]
struct Lines {
    decoder: Option<Box<dyn ScanlineDecoder>>,
    line_buf: Vec<u8>,
    mask_buf: Vec<u8>,
    src_remainder_buf: Vec<u8>,
}

impl Lines {
    /// The bytes of an undecoded line that is here.
    fn src_line(&self, src: &SrcLine) -> &[u8] {
        match src {
            SrcLine::Decoder => self.decoder.as_ref().map_or(&[], |decoder| decoder.line()),
            SrcLine::Remainder => &self.src_remainder_buf,
            SrcLine::Cached(_) | SrcLine::Stream(_) | SrcLine::None => &[],
        }
    }
}

/// Where the undecoded line that `GetScanline` starts from is: `src_line`.
#[derive(Debug, Clone)]
enum SrcLine {
    Cached(i32),
    Decoder,
    Stream(Range<usize>),
    Remainder,
    None,
}

/// Where the line that `GetScanline` returns is, and its length.
#[derive(Debug, Clone)]
enum DestLine {
    Line(usize),
    Mask(usize),
    Src(SrcLine, usize),
}

/// `IsValidDimension`
fn is_valid_dimension(value: i32) -> bool {
    const MAX_IMAGE_DIMENSION: i32 = 0x01FFFF;
    value > 0 && value <= MAX_IMAGE_DIMENSION
}

/// `GetBits8`: the sample of `nbits` bits at `bitpos`.
#[inline]
fn get_bits8(data: &[u8], bitpos: u64, nbits: u32) -> u32 {
    debug_assert!(matches!(nbits, 1 | 2 | 4 | 8 | 16));
    debug_assert!(bitpos & u64::from(nbits - 1) == 0);
    let index = (bitpos / 8) as usize;
    let byte = data.get(index).copied().map_or(0, u32::from);
    if nbits == 8 {
        return byte;
    }
    if nbits == 16 {
        return byte * 256 + data.get(index + 1).copied().map_or(0, u32::from);
    }
    (byte >> (8 - nbits - (bitpos % 8) as u32)) & ((1 << nbits) - 1)
}

/// `GetBitValue`
#[inline]
fn get_bit_value(src: &[u8], pos: usize) -> bool {
    src.get(pos / 8)
        .is_some_and(|byte| byte & (1 << (7 - pos % 8)) != 0)
}

/// `IsMaybeValidBitsPerComponent`: just to sanity check and filter out
/// obvious bad values.
fn is_maybe_valid_bits_per_component(bpc: i32) -> bool {
    (0..=16).contains(&bpc)
}

/// `IsAllowedBitsPerComponent`
fn is_allowed_bits_per_component(bpc: u32) -> bool {
    matches!(bpc, 1 | 2 | 4 | 8 | 16)
}

/// `IsColorIndexOutOfBounds`
#[inline]
fn is_color_index_out_of_bounds(index: u32, comp_datum: &CompData) -> bool {
    index < comp_datum.color_key_min || index > comp_datum.color_key_max
}

/// `AreColorIndicesOutOfBounds`
#[inline]
fn are_color_indices_out_of_bounds(indices: &[u8], comp_data: &[CompData]) -> bool {
    indices
        .iter()
        .zip(comp_data)
        .any(|(index, datum)| is_color_index_out_of_bounds(u32::from(*index), datum))
}

/// `IsPixelColorKeyRangeOutOfBounds`: returns true if any component of the
/// pixel starting at `bit_pos` falls outside the color key mask range (pixel
/// is opaque). Returns false if all components fall within the range (pixel
/// is transparent).
fn is_pixel_color_key_range_out_of_bounds(
    src: &[u8],
    mut bit_pos: u64,
    bpc: u32,
    comp_data: &[CompData],
) -> bool {
    for datum in comp_data {
        if is_color_index_out_of_bounds(get_bits8(src, bit_pos, bpc), datum) {
            return true;
        }
        bit_pos += u64::from(bpc);
    }
    false
}

/// `ColorSpaceOptionFromColorSpace`
fn color_space_option_from_color_space(cs: Option<&Rc<ColorSpace>>) -> ColorSpaceOption {
    match cs {
        None => ColorSpaceOption::None,
        Some(cs) if cs.get_family() == Family::Indexed => ColorSpaceOption::Indexed,
        Some(_) => ColorSpaceOption::Normal,
    }
}

/// `ArgbEncode(alpha, FXSYS_roundf(rgb.red * 255), ...)`
fn argb_from_rgb(alpha: u32, rgb: &RgbStruct<f32>) -> u32 {
    let to_int = |value: f32| fxsys_roundf(value * 255.0) as u32;
    argb_encode(alpha, to_int(rgb.red), to_int(rgb.green), to_int(rgb.blue))
}

/// The first `len` bytes, or what there is of them.
fn first(buf: &[u8], len: usize) -> &[u8] {
    &buf[..len.min(buf.len())]
}

/// Copies what fits of `src` to `dest`.
fn copy_line(dest: &mut [u8], src: &[u8]) {
    let n = dest.len().min(src.len());
    dest[..n].copy_from_slice(&src[..n]);
}

/// `CPDF_Document::GetOrCreateCodecContext`: what the JBIG2 images of a
/// document share.
fn get_or_create_codec_context(doc: Option<&Document>) -> Rc<RefCell<DocumentContext>> {
    if let Some(doc) = doc {
        if let Some(context) = doc.get_codec_context()
            && let Ok(context) = context.downcast::<RefCell<DocumentContext>>()
        {
            return context;
        }
        let context = Rc::new(RefCell::new(DocumentContext::new()));
        doc.set_codec_context(Some(Rc::clone(&context) as Rc<dyn std::any::Any>));
        return context;
    }
    Rc::new(RefCell::new(DocumentContext::new()))
}

/// `CPDF_DIB`: represents a device-independent bitmap parsed directly from a
/// PDF image stream. Handles image decoding, color space conversion, and
/// masking (e.g. color key masking).
pub struct Dib {
    // `CFX_DIBBase`
    format: DibFormat,
    width: i32,
    height: i32,
    pitch: u32,
    palette: Vec<u32>,

    document: Weak<Document>,
    stream: Rc<Stream>,
    dict: Rc<Dictionary>,
    stream_acc: Rc<StreamAcc>,
    color_space: Option<Rc<ColorSpace>>,
    bpc: u32,
    bpc_orig: i32,
    components: u32,
    family: Family,
    group_family: Family,
    matte_color: u32,
    load_mask: bool,
    default_decode: bool,
    image_mask: bool,
    do_bpc_check: bool,
    color_key: bool,
    has_mask: bool,
    comp_data: Vec<CompData>,
    lines: RefCell<Lines>,
    cached_bitmap: Option<DIBitmap>,
    mask: Option<Box<Dib>>,
    jpx_inline_data: JpxSMaskInlineData,
}

impl std::fmt::Debug for Dib {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dib")
            .field("format", &self.format)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bpc", &self.bpc)
            .field("components", &self.components)
            .field("family", &self.family)
            .field("decoder", &self.stream_acc.get_image_decoder())
            .field("has_mask", &self.mask.is_some())
            .finish_non_exhaustive()
    }
}

impl Dib {
    /// `CPDF_DIB(CPDF_Document* doc, RetainPtr<const CPDF_Stream> pStream)`:
    /// the image of `stream`, to be loaded.
    pub fn new(document: Weak<Document>, stream: Rc<Stream>) -> Dib {
        Dib {
            format: DibFormat::Invalid,
            width: 0,
            height: 0,
            pitch: 0,
            palette: Vec::new(),
            document,
            dict: stream.get_dict(),
            stream,
            stream_acc: Rc::new(StreamAcc::new(None)),
            color_space: None,
            bpc: 0,
            bpc_orig: 0,
            components: 0,
            family: Family::Unknown,
            group_family: Family::Unknown,
            matte_color: 0,
            load_mask: false,
            default_decode: true,
            image_mask: false,
            do_bpc_check: true,
            color_key: false,
            has_mask: false,
            comp_data: Vec::new(),
            lines: RefCell::new(Lines::default()),
            cached_bitmap: None,
            mask: None,
            jpx_inline_data: JpxSMaskInlineData::default(),
        }
    }

    /// `CPDF_DIB::GetColorSpace`
    pub fn get_color_space(&self) -> Option<Rc<ColorSpace>> {
        self.color_space.clone()
    }

    /// `CPDF_DIB::GetMatteColor`: the /Matte of the soft mask as ARGB with
    /// an alpha of 0; `0xFFFFFFFF` if there is none.
    pub fn get_matte_color(&self) -> u32 {
        self.matte_color
    }

    /// `CPDF_DIB::IsJBigImage`
    pub fn is_jbig_image(&self) -> bool {
        self.stream_acc.get_image_decoder() == "JBIG2Decode"
    }

    /// `CPDF_DIB::Load`: loads the image alone, without a mask and without
    /// the resources of a page.
    ///
    /// The data of a JBIG2 image is decoded here too, which in the original
    /// the caller goes on to do.
    pub fn load(&mut self) -> Result<(), DibError> {
        self.load_internal(None, None)?;
        let state = self.create_decoder(0)?;
        self.continue_internal()?;
        if state == LoadState::Continue {
            self.continue_load_dib_base(false)?;
        }
        Ok(())
    }

    /// `CPDF_DIB::StartLoadDIBBase` and `CPDF_DIB::ContinueLoadDIBBase` to
    /// the end: loads the image and, with `has_mask`, its mask.
    ///
    /// * `form_resources` are only looked at for an inline image, which may
    ///   name a colour space in them.
    /// * `group_family` is the colour space of the transparency group the
    ///   image is drawn in, and `load_mask` says that it is drawn for a soft
    ///   mask: a DeviceCMYK image in a DeviceCMYK group is then converted by
    ///   the simple formula.
    /// * `max_size_required` is the size the image is drawn at, or 0 by 0: a
    ///   JPEG image that is much larger is decoded smaller, by 2, 4 or 8.
    pub fn load_dib_base(
        &mut self,
        has_mask: bool,
        form_resources: Option<&Dictionary>,
        page_resources: Option<&Dictionary>,
        group_family: Family,
        load_mask: bool,
        max_size_required: Size,
    ) -> Result<(), DibError> {
        let (state, mask_state) = self.start_load_dib_base(
            has_mask,
            form_resources,
            page_resources,
            group_family,
            load_mask,
            max_size_required,
        )?;
        if state == LoadState::Continue || mask_state == LoadState::Continue {
            self.continue_load_dib_base(mask_state == LoadState::Continue)?;
        }
        Ok(())
    }

    /// `CPDF_DIB::ContinueInternal`
    fn continue_internal(&mut self) -> Result<(), DibError> {
        if self.image_mask {
            self.set_mask_properties();
        } else {
            let bpp = self.bpc.wrapping_mul(self.components);
            if bpp == 0 {
                return Err(DibError::BitsPerComponent);
            }

            self.format = if bpp == 1 {
                DibFormat::Rgb1bpp
            } else if bpp <= 8 {
                DibFormat::Rgb8bpp
            } else {
                DibFormat::Bgr
            };
        }

        let mut pitch =
            calculate_pitch32(self.format.bpp(), self.width).ok_or(DibError::TooLarge)?;

        self.lines.get_mut().line_buf = vec![0; pitch as usize];
        self.load_palette();
        if self.color_key {
            self.format = DibFormat::Bgra;
            pitch = calculate_pitch32(self.format.bpp(), self.width).ok_or(DibError::TooLarge)?;
            self.lines.get_mut().mask_buf = vec![0; pitch as usize];
        }
        self.pitch = pitch;
        Ok(())
    }

    /// `CPDF_DIB::StartLoadDIBBase`: the state of the image and that of its
    /// mask. An image that is to be continued is JBIG2 data that is not
    /// decoded yet.
    fn start_load_dib_base(
        &mut self,
        has_mask: bool,
        form_resources: Option<&Dictionary>,
        page_resources: Option<&Dictionary>,
        group_family: Family,
        load_mask: bool,
        max_size_required: Size,
    ) -> Result<(LoadState, LoadState), DibError> {
        self.has_mask = has_mask;
        self.group_family = group_family;
        self.load_mask = load_mask;

        let form_resources = form_resources.filter(|_| self.stream.is_inline());

        self.load_internal(form_resources, page_resources)?;

        let mut resolution_levels_to_skip = 0;
        if max_size_required.width != 0 && max_size_required.height != 0 {
            resolution_levels_to_skip = (self.width / max_size_required.width)
                .min(self.height / max_size_required.height)
                .max(1)
                .ilog2() as u8;
        }

        let created_decoder = self.create_decoder(resolution_levels_to_skip)?;
        self.continue_internal()?;

        let loaded_mask = if self.has_mask {
            self.start_load_mask()
        } else {
            LoadState::Success
        };
        Ok((created_decoder, loaded_mask))
    }

    /// `CPDF_DIB::ContinueLoadDIBBase`: decodes the JBIG2 data that
    /// `start_load_dib_base` left, of the image, of the mask, or of both.
    ///
    /// As in the original, JBIG2 data of the mask that cannot be decoded
    /// makes the image fail as well, unless the image is JBIG2 itself: then
    /// it is only without its mask. `mask_to_continue` is
    /// `status_ == kContinue`.
    fn continue_load_dib_base(&mut self, mask_to_continue: bool) -> Result<(), DibError> {
        if !self.is_jbig_image() {
            if mask_to_continue {
                return self.continue_load_mask_dib();
            }
            // A JPEG 2000 image that is the mask of a JBIG2 image comes here
            // although it is loaded, and is refused.
            return if self.stream_acc.get_image_decoder() == "JPXDecode" {
                Err(DibError::Jpx)
            } else {
                Ok(())
            };
        }

        if let Err(error) = self.decode_jbig2() {
            self.cached_bitmap = None;
            return Err(error);
        }

        if self.has_mask {
            // The result of this is not looked at.
            let _ = self.continue_load_mask_dib();
        }
        Ok(())
    }

    /// The part of `CPDF_DIB::ContinueLoadDIBBase` that decodes the JBIG2
    /// data into `cached_bitmap_`.
    fn decode_jbig2(&mut self) -> Result<(), DibError> {
        let global_acc = self
            .stream_acc
            .get_image_param()
            .and_then(|params| params.get_stream_for("JBIG2Globals"))
            .map(|globals| {
                let mut acc = StreamAcc::new(globals);
                acc.load_all_data_filtered();
                acc
            });
        let (global_span, global_key) = global_acc
            .as_ref()
            .map_or((&[][..], 0), |acc| (acc.get_span(), acc.key_for_cache()));

        let Some(cached_bitmap) = &mut self.cached_bitmap else {
            return Err(DibError::Jbig2);
        };
        let document_context = get_or_create_codec_context(self.document.upgrade().as_deref());
        let pitch = cached_bitmap.pitch();
        let status = Jbig2Decoder::start_decode(
            &mut Jbig2Context::new(),
            &mut document_context.borrow_mut(),
            self.width as u32,
            self.height as u32,
            self.stream_acc.get_span(),
            self.stream_acc.key_for_cache(),
            global_span,
            global_key,
            cached_bitmap.writable_buffer(),
            pitch,
            /*reject_large_regions_when_fuzzing=*/ false,
        );
        if status == FxCodecStatus::Error {
            return Err(DibError::Jbig2);
        }
        Ok(())
    }

    /// `CPDF_DIB::LoadColorInfo`
    fn load_color_info(
        &mut self,
        form_resources: Option<&Dictionary>,
        page_resources: Option<&Dictionary>,
    ) -> Result<(), DibError> {
        let decoder_array = get_decoder_array(&self.dict).ok_or(DibError::Filter)?;
        let filter = decoder_array
            .last()
            .map(|(filter, _)| filter.as_bytes())
            .unwrap_or_default();

        self.bpc_orig = self.dict.get_integer_for("BitsPerComponent");
        if !is_maybe_valid_bits_per_component(self.bpc_orig) {
            return Err(DibError::BitsPerComponent);
        }

        self.image_mask = self.dict.get_boolean_for("ImageMask", false);

        if self.image_mask || !self.dict.key_exist("ColorSpace") {
            if !self.image_mask && filter == b"JPXDecode" {
                self.do_bpc_check = false;
                return Ok(());
            }
            self.image_mask = true;
            self.bpc = 1;
            self.components = 1;
            let decode = self.dict.get_array_for("Decode");
            self.default_decode = decode.is_none_or(|decode| decode.get_integer_at(0) == 0);
            return Ok(());
        }

        let cs_obj = self
            .dict
            .get_direct_object_for("ColorSpace")
            .ok_or(DibError::ColorSpace)?;

        let doc_page_data = self
            .document
            .upgrade()
            .and_then(|doc| DocPageData::from_document(&doc))
            .ok_or(DibError::ColorSpace)?;
        if form_resources.is_some() {
            self.color_space = doc_page_data.get_color_space(Some(&cs_obj), form_resources);
        }
        if self.color_space.is_none() {
            self.color_space = doc_page_data.get_color_space(Some(&cs_obj), page_resources);
        }
        let color_space = self.color_space.as_ref().ok_or(DibError::ColorSpace)?;

        // If the checks above failed to find a colorspace, and the next line
        // to set `components` does not get reached, then a decoder can try to
        // set `components` based on the number of channels in the image being
        // decoded.
        self.components = color_space.component_count();
        self.family = color_space.get_family();
        if self.family == Family::Pattern {
            // Per ISO 32000-1:2008, section 8.9.5.1, table 89, the ColorSpace
            // entry of an image dictionary can be any type of color space
            // except Pattern.
            return Err(DibError::ColorSpace);
        }
        if self.family == Family::ICCBased && cs_obj.is_name() {
            match cs_obj.get_string().as_bytes() {
                b"DeviceGray" => self.components = 1,
                b"DeviceRGB" => self.components = 3,
                b"DeviceCMYK" => self.components = 4,
                _ => {}
            }
        }

        if !self.validate_dict_param(filter) {
            return Err(DibError::BitsPerComponent);
        }

        if !self.get_decode_and_mask_array() {
            return Err(DibError::ColorSpace);
        }
        Ok(())
    }

    /// `CPDF_DIB::GetDecodeAndMaskArray`: false without a colour space.
    fn get_decode_and_mask_array(&mut self) -> bool {
        let Some(color_space) = &self.color_space else {
            return false;
        };

        self.comp_data
            .resize(self.components as usize, CompData::default());
        let max_data = (1_i32 << self.bpc) - 1;
        if let Some(decode) = self.dict.get_array_for("Decode") {
            for (i, comp) in self.comp_data.iter_mut().enumerate() {
                comp.decode_min = decode.get_float_at(i * 2);
                let max = decode.get_float_at(i * 2 + 1);
                comp.decode_step = (max - comp.decode_min) / max_data as f32;
                let (_, def_min, mut def_max) = color_space.get_default_value(i as i32);
                if self.family == Family::Indexed {
                    def_max = max_data as f32;
                }
                if def_min != comp.decode_min || def_max != max {
                    self.default_decode = false;
                }
            }
        } else {
            for (i, comp) in self.comp_data.iter_mut().enumerate() {
                let (_, def_min, mut def_max) = color_space.get_default_value(i as i32);
                if self.family == Family::Indexed {
                    def_max = max_data as f32;
                }
                comp.decode_min = def_min;
                comp.decode_step = (def_max - def_min) / max_data as f32;
            }
        }
        if self.dict.key_exist("SMask") {
            return true;
        }

        let Some(mask) = self.dict.get_direct_object_for("Mask") else {
            return true;
        };

        if let Some(array) = mask.as_array() {
            if array.size() >= self.components as usize * 2 {
                for (i, comp) in self.comp_data.iter_mut().enumerate() {
                    let min_num = array.get_integer_at(i * 2);
                    let max_num = array.get_integer_at(i * 2 + 1);
                    comp.color_key_min = min_num.max(0) as u32;
                    comp.color_key_max = max_num.clamp(0, max_data) as u32;
                }
            }
            self.color_key = true;
        }
        true
    }

    /// `CPDF_DIB::CreateDecoder`
    fn create_decoder(&mut self, resolution_levels_to_skip: u8) -> Result<LoadState, DibError> {
        let decoder = self.stream_acc.get_image_decoder();
        if decoder.is_empty() {
            return Ok(LoadState::Success);
        }

        if self.do_bpc_check && self.bpc == 0 {
            return Err(DibError::BitsPerComponent);
        }

        if decoder == "JPXDecode" {
            self.cached_bitmap = self.load_jpx_bitmap(resolution_levels_to_skip);
            return if self.cached_bitmap.is_some() {
                Ok(LoadState::Success)
            } else {
                Err(DibError::Jpx)
            };
        }

        if decoder == "JBIG2Decode" {
            let format = if self.image_mask {
                DibFormat::Mask1bpp
            } else {
                DibFormat::Rgb1bpp
            };
            self.cached_bitmap = DIBitmap::with_size(self.width, self.height, format);
            return if self.cached_bitmap.is_some() {
                Ok(LoadState::Continue)
            } else {
                Err(DibError::TooLarge)
            };
        }

        let src_span = AccData(Rc::clone(&self.stream_acc));
        let params = self.stream_acc.get_image_param();
        let (width, height) = (self.width, self.height);
        let (components, bpc) = (self.components as i32, self.bpc as i32);
        let scanline_decoder = match decoder.as_bytes() {
            b"CCITTFaxDecode" => create_fax_decoder(src_span, width, height, params.as_deref()),
            b"FlateDecode" => {
                create_flate_decoder(src_span, width, height, components, bpc, params.as_deref())
            }
            b"RunLengthDecode" => {
                basic::create_run_length_decoder(src_span, width, height, components, bpc)
            }
            b"DCTDecode" => {
                self.create_dct_decoder(params.as_deref(), resolution_levels_to_skip)?
            }
            _ => None,
        }
        .ok_or(DibError::Decoder)?;

        let requested_pitch =
            calculate_pitch8(self.bpc, self.components, self.width).ok_or(DibError::TooLarge)?;
        let provided_pitch = calculate_pitch8(
            scanline_decoder.get_bpc() as u32,
            scanline_decoder.count_comps() as u32,
            scanline_decoder.get_width(),
        )
        .ok_or(DibError::TooLarge)?;
        if provided_pitch < requested_pitch {
            return Err(DibError::ShortRows);
        }
        self.lines.get_mut().decoder = Some(scanline_decoder);
        Ok(LoadState::Success)
    }

    /// `CPDF_DIB::ComponentCountMatchesColorSpace`: whether `components`
    /// matches the color space's own component count, which is the condition
    /// under which a scanline gets translated at all. The two can disagree
    /// because `load_color_info` overrides `components` for an ICCBased color
    /// space named DeviceGray, DeviceRGB or DeviceCMYK. Returns false when
    /// there is no color space.
    fn component_count_matches_color_space(&self) -> bool {
        self.color_space
            .as_ref()
            .is_some_and(|cs| self.components == cs.component_count())
    }

    /// `CPDF_DIB::ShouldDecodeJpegToBgr`: whether the JPEG decoder should be
    /// asked to emit BGR-ordered scanlines. Only true when `get_scanline`'s
    /// only transformation of the decoded RGB scanline would be
    /// `translate_scanline_24bpp_default_decode`'s per-pixel RGB-to-BGR swap,
    /// which a BGR decode makes a pass-through:
    ///
    /// - a default Decode array (no per-component decode arithmetic),
    /// - no color key mask (its comparisons read components in R,G,B order),
    /// - a color space whose whole translation is the bare swap: DeviceRGB,
    ///   CalRGB, or ICCBased with an sRGB profile; every other case goes
    ///   through a real conversion,
    /// - 3 components at 8 bpc (the swap case).
    fn should_decode_jpeg_to_bgr(&self) -> bool {
        if !self.default_decode || self.color_key || self.components != 3 || self.bpc != 8 {
            return false;
        }
        if self.family == Family::DeviceRGB || self.family == Family::CalRGB {
            return true;
        }
        // For an sRGB profile the whole translation of an ICCBased space is
        // the swap. Any other profile converts through the alternate color
        // space instead, which is not a swap, so those keep the translate
        // path.
        if self.family == Family::ICCBased && self.component_count_matches_color_space() {
            return self
                .color_space
                .as_ref()
                .and_then(|cs| cs.get_icc_profile())
                .is_some_and(|profile| profile.is_srgb());
        }
        false
    }

    /// `JpegModule::CreateDecoder` for this image, whose size becomes that
    /// of the decoder.
    ///
    /// libjpeg may have decoded at a reduced size (`scale_denom`), and its
    /// dimensions are authoritative in any case: the scanline reads, the
    /// pitch check in `create_decoder`, and the image cache (which decides
    /// when to re-decode at a higher resolution) must all agree with the
    /// number of pixels the decoder actually produces.
    fn create_jpeg_decoder(
        &mut self,
        color_transform: bool,
        scale_denom: u32,
    ) -> Option<Box<dyn ScanlineDecoder>> {
        let decoder = jpeg::create_decoder(
            AccData(Rc::clone(&self.stream_acc)),
            self.width as u32,
            self.height as u32,
            self.components as i32,
            color_transform,
            scale_denom,
            self.should_decode_jpeg_to_bgr(),
        )?;
        self.width = decoder.get_width();
        self.height = decoder.get_height();
        Some(decoder)
    }

    /// `CPDF_DIB::CreateDCTDecoder`: `Ok(None)` is what the caller treats as
    /// a decoder that cannot be made.
    fn create_dct_decoder(
        &mut self,
        params: Option<&Dictionary>,
        resolution_levels_to_skip: u8,
    ) -> Result<Option<Box<dyn ScanlineDecoder>>, DibError> {
        // libjpeg can decode directly at 1/2, 1/4, or 1/8 scale via DCT
        // scaling, which is much cheaper than decoding at full resolution and
        // downscaling afterwards. Cap at 1/8 (the largest power-of-two
        // scaling libjpeg supports).
        let scale_denom = 1_u32 << resolution_levels_to_skip.min(3);
        let color_transform =
            params.is_none_or(|params| params.get_integer_for_or("ColorTransform", 1) != 0);
        if let Some(decoder) = self.create_jpeg_decoder(color_transform, scale_denom) {
            return Ok(Some(decoder));
        }

        // The dictionary does not say what the JPEG data has. The header of
        // the data wins.
        let info = jpeg::load_info(self.stream_acc.get_span()).ok_or(DibError::Decoder)?;
        self.width = info.width as i32;
        self.height = info.height as i32;

        if !is_valid_jpeg_component(info.num_components)
            || !is_valid_jpeg_bits_per_component(info.bits_per_components)
        {
            return Err(DibError::Decoder);
        }

        if self.components == info.num_components as u32 {
            self.bpc = info.bits_per_components as u32;
            return Ok(self.create_jpeg_decoder(info.color_transform, scale_denom));
        }

        self.components = info.num_components as u32;
        self.comp_data.clear();
        if let Some(color_space) = &self.color_space {
            let colorspace_comps = color_space.component_count();
            let fits = match self.family {
                Family::DeviceGray | Family::DeviceRGB | Family::DeviceCMYK => {
                    let min_comps = ColorSpace::components_for_family(self.family);
                    colorspace_comps >= min_comps && self.components >= min_comps
                }
                Family::Lab => self.components == 3 && colorspace_comps >= 3,
                Family::ICCBased => {
                    IccTransform::is_valid_icc_components(colorspace_comps as i32)
                        && IccTransform::is_valid_icc_components(self.components as i32)
                        && colorspace_comps >= self.components
                }
                _ => colorspace_comps == self.components,
            };
            if !fits {
                return Err(DibError::JpegComponents);
            }
        }
        // Without a colour space this fails.
        if !self.get_decode_and_mask_array() {
            return Err(DibError::JpegComponents);
        }

        self.bpc = info.bits_per_components as u32;
        Ok(self.create_jpeg_decoder(info.color_transform, scale_denom))
    }

    /// `CPDF_DIB::LoadJpxBitmap`
    fn load_jpx_bitmap(&mut self, mut resolution_levels_to_skip: u8) -> Option<DIBitmap> {
        if self.image_mask {
            debug_assert!(self.color_space.is_none());
            debug_assert!(self.bpc == 1 && self.components == 1);

            // Keep full resolution for 1-bit masks.
            resolution_levels_to_skip = 0;
        }

        let mut decoder = JpxDecoder::create(
            self.stream_acc.get_span(),
            color_space_option_from_color_space(self.color_space.as_ref()),
            resolution_levels_to_skip,
            /*strict_mode=*/ true,
        )?;

        self.width >>= resolution_levels_to_skip;
        self.height >>= resolution_levels_to_skip;

        if !decoder.start_decode() {
            return None;
        }

        let image_info = decoder.get_info();
        if (image_info.width as i32) < self.width || (image_info.height as i32) < self.height {
            return None;
        }

        if self.image_mask {
            // ISO 32000-1:2008 section 7.4.9: JPX masks must be 1-channel,
            // 1-bit.
            if !decoder.can_decode_1bpp() {
                return None;
            }

            let mut result_bitmap = DIBitmap::with_size(
                image_info.width as i32,
                image_info.height as i32,
                DibFormat::Mask1bpp,
            )?;
            let pitch = result_bitmap.pitch();
            return decoder
                .decode_1bpp(result_bitmap.writable_buffer(), pitch)
                .then_some(result_bitmap);
        }

        let conversion = JpxDecodeConversion::create(&image_info, self.color_space.as_ref())?;
        if let Some(override_colorspace) = &conversion.override_colorspace {
            self.color_space = override_colorspace.clone();
        }

        if let Some(jpx_components_count) = conversion.jpx_components_count {
            debug_assert!(self.components == 0);
            self.components = u32::try_from(jpx_components_count).ok()?;
            if self.components == 0 {
                return None;
            }
        }
        // Otherwise `load_color_info` already set `components`.

        // The color space can ask for more components than the JPX image has,
        // e.g. a DeviceN color space with 4 colorants for a 2-component
        // image. `decode` cannot provide them.
        if self.components > image_info.channels {
            return None;
        }

        let (width, height) = (conversion.width, image_info.height);
        let mut result_bitmap =
            DIBitmap::with_size(width as i32, height as i32, conversion.format)?;
        result_bitmap.clear(0xFFFFFFFF);
        let pitch = result_bitmap.pitch();
        if !decoder.decode(
            result_bitmap.writable_buffer(),
            pitch,
            conversion.swap_rgb,
            self.components,
        ) {
            return None;
        }

        if conversion.convert_argb_to_rgb {
            result_bitmap = self.convert_argb_jpx_bitmap_to_rgb(&result_bitmap, width, height)?;
        } else if self.bpc < 8
            && self
                .color_space
                .as_ref()
                .is_some_and(|cs| cs.get_family() == Family::Indexed)
        {
            let scale = 8 - self.bpc;
            for row in 0..height {
                for pixel in result_bitmap
                    .writable_scanline(row as i32)
                    .iter_mut()
                    .take(width as usize)
                {
                    // A shift by 8, of an image without /BitsPerComponent,
                    // is one of an `int` in C++.
                    *pixel = (u32::from(*pixel) >> scale) as u8;
                }
            }
        }

        // TODO(crbug.com/42270756): Handle SMaskInData entries for different
        // color space types.

        self.bpc = 8;
        Some(result_bitmap)
    }

    /// `CPDF_DIB::ConvertArgbJpxBitmapToRgb`: with /SMaskInData 1 the alpha
    /// of the image becomes its mask and the colours are blended with white;
    /// else the alpha is dropped.
    fn convert_argb_jpx_bitmap_to_rgb(
        &mut self,
        argb_bitmap: &DIBitmap,
        width: u32,
        height: u32,
    ) -> Option<DIBitmap> {
        debug_assert!(self.components == 3);
        let mut rgb_bitmap = DIBitmap::with_size(width as i32, height as i32, DibFormat::Bgr)?;
        let smask_in_data = self.dict.get_integer_for("SMaskInData") == 1;
        if smask_in_data {
            // TODO(thestig): Acrobat does not support "/SMaskInData 1"
            // combined with filters. Check for that and fail early.
            debug_assert!(self.jpx_inline_data.data.is_empty());
            self.jpx_inline_data.width = width;
            self.jpx_inline_data.height = height;
        }
        for row in 0..height as i32 {
            let src = argb_bitmap.scanline(row).as_chunks::<4>().0;
            let dest = rgb_bitmap.writable_scanline(row).as_chunks_mut::<3>().0;
            for (input, output) in src.iter().take(width as usize).zip(dest) {
                if smask_in_data {
                    let alpha = u32::from(input[3]);
                    self.jpx_inline_data.data.push(input[3]);
                    for (from, to) in input.iter().zip(output) {
                        *to = ((u32::from(*from) * alpha + 255 * (255 - alpha)) / 255) as u8;
                    }
                } else {
                    output.copy_from_slice(&input[..3]);
                }
            }
        }
        Some(rgb_bitmap)
    }

    /// `CPDF_DIB::LoadInternal`
    fn load_internal(
        &mut self,
        form_resources: Option<&Dictionary>,
        page_resources: Option<&Dictionary>,
    ) -> Result<(), DibError> {
        self.dict = self.stream.get_dict();
        self.width = self.dict.get_integer_for("Width");
        self.height = self.dict.get_integer_for("Height");
        if !is_valid_dimension(self.width) || !is_valid_dimension(self.height) {
            return Err(DibError::Dimension);
        }

        self.load_color_info(form_resources, page_resources)?;

        if self.do_bpc_check && (self.bpc == 0 || self.components == 0) {
            return Err(DibError::BitsPerComponent);
        }

        let src_size = calculate_pitch8(self.bpc, self.components, self.width)
            .and_then(|pitch| pitch.checked_mul(self.height as u32))
            .ok_or(DibError::TooLarge)?;

        let mut stream_acc = StreamAcc::new(Rc::clone(&self.stream));
        stream_acc.load_all_data_image_acc(src_size);
        self.stream_acc = Rc::new(stream_acc);
        if self.stream_acc.get_span().is_empty() {
            return Err(DibError::NoData);
        }
        Ok(())
    }

    /// `CPDF_DIB::StartLoadMask`
    fn start_load_mask(&mut self) -> LoadState {
        self.matte_color = 0xFFFFFFFF;

        if !self.jpx_inline_data.data.is_empty() {
            let dict = Dictionary::new();
            dict.set_for("Type", Name::new("XObject"));
            dict.set_for("Subtype", Name::new("Image"));
            dict.set_for("ColorSpace", Name::new("DeviceGray"));
            dict.set_for("Width", Number::new_int(self.jpx_inline_data.width as i32));
            dict.set_for(
                "Height",
                Number::new_int(self.jpx_inline_data.height as i32),
            );
            dict.set_for("BitsPerComponent", Number::new_int(8));

            let data = self.jpx_inline_data.data.clone();
            return self.start_load_mask_dib(Stream::from_data(data, dict));
        }

        let Some(mask) = self.dict.get_stream_for("SMask") else {
            let mask = self
                .dict
                .get_direct_object_for("Mask")
                .and_then(|mask| mask.as_stream().cloned());
            return match mask {
                Some(mask) => self.start_load_mask_dib(mask),
                None => LoadState::Success,
            };
        };

        if let Some(matte) = mask.get_dict().get_array_for("Matte")
            && let Some(color_space) = &self.color_space
            && matte.size() == self.components as usize
            && color_space.component_count() <= self.components
        {
            let colors = read_array_elements_to_vector(&matte, self.components as usize);
            self.matte_color = argb_from_rgb(0, &color_space.get_rgb_or_zeros_on_error(&colors));
        }
        self.start_load_mask_dib(mask)
    }

    /// `CPDF_DIB::ContinueLoadMaskDIB`: a mask that fails is dropped.
    fn continue_load_mask_dib(&mut self) -> Result<(), DibError> {
        let Some(mask) = &mut self.mask else {
            return Ok(());
        };
        if mask.continue_load_dib_base(false).is_err() {
            self.mask = None;
            return Err(DibError::Mask);
        }
        Ok(())
    }

    /// `CPDF_DIB::DetachMask`: the mask, which leaves the image.
    pub fn detach_mask(&mut self) -> Option<Dib> {
        self.mask.take().map(|mask| *mask)
    }

    /// `CPDF_DIB::StartLoadMaskDIB`: a mask that fails is dropped.
    fn start_load_mask_dib(&mut self, mask_stream: Rc<Stream>) -> LoadState {
        let mut mask = Dib::new(self.document.clone(), mask_stream);
        match mask.start_load_dib_base(false, None, None, Family::Unknown, false, Size::new(0, 0)) {
            Ok((state, _)) => {
                self.mask = Some(Box::new(mask));
                state
            }
            Err(_) => {
                self.mask = None;
                LoadState::Success
            }
        }
    }

    /// `CFX_DIBBase::SetPaletteArgb`
    fn set_palette_argb(&mut self, index: usize, color: u32) {
        if self.palette.is_empty() {
            // `BuildPalette`
            self.palette = match self.format.bpp() {
                1 => vec![0xff000000, 0xffffffff],
                8 => (0..256).map(|i| argb_encode(0xff, i, i, i)).collect(),
                _ => return,
            };
        }
        if let Some(entry) = self.palette.get_mut(index) {
            *entry = color;
        }
    }

    /// `CPDF_DIB::LoadPalette`
    fn load_palette(&mut self) {
        let Some(color_space) = self.color_space.clone() else {
            return;
        };

        if self.bpc == 0 {
            return;
        }

        let bits = self.bpc.checked_mul(self.components).unwrap_or(255);
        if bits > 8 {
            return;
        }

        if bits == 1 {
            if self.default_decode
                && (self.family == Family::DeviceGray || self.family == Family::DeviceRGB)
            {
                return;
            }
            if color_space.component_count() > 3 {
                return;
            }
            let Some(comp) = self.comp_data.first().copied() else {
                return;
            };
            let mut color_values = [comp.decode_min; 3];

            let argb0 = argb_from_rgb(255, &color_space.get_rgb_or_zeros_on_error(&color_values));
            let argb1 = if color_space
                .as_indexed_cs()
                .is_some_and(|indexed_cs| indexed_cs.get_max_index() == 0)
            {
                // If an indexed color space's hival value is 0, only 1 color
                // is specified in the lookup table. Another color should be
                // set to 0xFF000000 by default to set the range of the color
                // space.
                0xFF000000
            } else {
                for value in &mut color_values {
                    *value += comp.decode_step;
                }
                argb_from_rgb(255, &color_space.get_rgb_or_zeros_on_error(&color_values))
            };

            if argb0 != 0xFF000000 || argb1 != 0xFFFFFFFF {
                self.set_palette_argb(0, argb0);
                self.set_palette_argb(1, argb1);
            }
            return;
        }
        if self.bpc == 8
            && self.default_decode
            && Rc::ptr_eq(&color_space, &ColorSpace::get_stock_cs(Family::DeviceGray))
        {
            return;
        }

        let palette_count = 1_u32 << bits;
        // Using at least 16 elements due to the call color_space->get_rgb().
        let mut color_values = vec![0.0_f32; self.components.max(16) as usize];
        for i in 0..palette_count {
            let mut color_data = i;
            for (value, comp) in color_values.iter_mut().zip(&self.comp_data) {
                let encoded_component = color_data % (1 << self.bpc);
                color_data /= 1 << self.bpc;
                *value = comp.decode_min + comp.decode_step * encoded_component as f32;
            }
            let components = color_space.component_count();
            let rgb = if self.components == 1 && self.family == Family::ICCBased && components > 1 {
                let temp_buf = vec![color_values[0]; components as usize];
                color_space.get_rgb_or_zeros_on_error(&temp_buf)
            } else {
                color_space.get_rgb_or_zeros_on_error(&color_values)
            };
            self.set_palette_argb(i as usize, argb_from_rgb(255, &rgb));
        }
    }

    /// `CPDF_DIB::ValidateDictParam`
    fn validate_dict_param(&mut self, filter: &[u8]) -> bool {
        self.bpc = self.bpc_orig as u32;

        // Per spec, `bpc` should always be 8 for RunLengthDecode, but too many
        // documents do not conform to it. So skip this check.

        if filter == b"JPXDecode" {
            self.do_bpc_check = false;
            return true;
        }

        if filter == b"CCITTFaxDecode" || filter == b"JBIG2Decode" {
            self.bpc = 1;
            self.components = 1;
        } else if filter == b"DCTDecode" {
            self.bpc = 8;
        }

        if !is_allowed_bits_per_component(self.bpc) {
            self.bpc = 0;
            return false;
        }
        true
    }

    /// `CPDF_DIB::TranslateScanline24bpp`
    fn translate_scanline_24bpp(&self, dest_scan: &mut [u8], src_scan: &[u8]) {
        if self.bpc == 0 {
            return;
        }

        if self.translate_scanline_24bpp_default_decode(dest_scan, src_scan) {
            return;
        }

        let Some(color_space) = &self.color_space else {
            return;
        };
        // Using at least 16 elements due to the call color_space->get_rgb().
        let mut color_values = vec![0.0_f32; self.components.max(16) as usize];
        let mut src_bit_pos = 0_u64;
        let trans_mask = self.trans_mask();
        for dest in dest_scan
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .take(self.width as usize)
        {
            for (value, comp) in color_values.iter_mut().zip(&self.comp_data) {
                let data = get_bits8(src_scan, src_bit_pos, self.bpc);
                *value = comp.decode_min + comp.decode_step * data as f32;
                src_bit_pos += u64::from(self.bpc);
            }
            let rgb = if trans_mask {
                let k = 1.0 - color_values[3];
                RgbStruct {
                    red: (1.0 - color_values[0]) * k,
                    green: (1.0 - color_values[1]) * k,
                    blue: (1.0 - color_values[2]) * k,
                }
            } else {
                color_space.get_rgb_or_zeros_on_error(&color_values)
            };
            // Truncates. A NaN gives 0.
            let to_byte = |value: f32| (clamp(value, 0.0, 1.0) * 255.0) as u8;
            *dest = [to_byte(rgb.blue), to_byte(rgb.green), to_byte(rgb.red)];
        }
    }

    /// `CPDF_DIB::TranslateScanline24bppDefaultDecode`: false if the samples
    /// have to be converted one by one.
    fn translate_scanline_24bpp_default_decode(
        &self,
        dest_scan: &mut [u8],
        src_scan: &[u8],
    ) -> bool {
        if !self.default_decode {
            return false;
        }

        let width = self.width as usize;
        if self.family != Family::DeviceRGB && self.family != Family::CalRGB {
            if self.bpc != 8 {
                return false;
            }

            if self.component_count_matches_color_space()
                && let Some(color_space) = &self.color_space
            {
                color_space.translate_image_line(dest_scan, src_scan, width, self.trans_mask());
            }
            return true;
        }

        if self.components != 3 {
            return true;
        }

        let dest_pixels = dest_scan.as_chunks_mut::<3>().0.iter_mut().take(width);
        match self.bpc {
            // The whole translation is the per-pixel RGB-to-BGR byte swap.
            8 => reverse_rgb(dest_scan, src_scan, width),
            16 => {
                // Keep each component's high byte, in BGR order.
                for (src, dest) in src_scan.as_chunks::<6>().0.iter().zip(dest_pixels) {
                    *dest = [src[4], src[2], src[0]];
                }
            }
            bpc => {
                // Fewer than 8 bits per component: read each component out of
                // the bit stream and scale it to 8 bits. `get_scanline` sends
                // images with bpc * components <= 8 down a different path
                // before reaching here, so with the 3 components this
                // function requires, only 4 bits per component arrives.
                let max_data = (1_u32 << bpc) - 1;
                let mut src_bit_pos = 0;
                for dest in dest_pixels {
                    for out in dest.iter_mut().rev() {
                        let data = get_bits8(src_scan, src_bit_pos, bpc).min(max_data);
                        *out = (data * 255 / max_data) as u8;
                        src_bit_pos += u64::from(bpc);
                    }
                }
            }
        }
        true
    }

    /// The bytes of an undecoded line that is neither the decoder's nor in
    /// the remainder buffer.
    fn own_src_line(&self, src: &SrcLine) -> &[u8] {
        match src {
            SrcLine::Cached(line) => self
                .cached_bitmap
                .as_ref()
                .map_or(&[], |bitmap| bitmap.scanline(*line)),
            SrcLine::Stream(range) => self
                .stream_acc
                .get_span()
                .get(range.clone())
                .unwrap_or_default(),
            SrcLine::Decoder | SrcLine::Remainder | SrcLine::None => &[],
        }
    }

    /// The first part of `CPDF_DIB::GetScanline`: finds or decodes the line.
    fn load_src_line(&self, lines: &mut Lines, line: i32, src_pitch: u32) -> SrcLine {
        if let Some(cached_bitmap) = &self.cached_bitmap
            && src_pitch <= cached_bitmap.pitch()
        {
            return SrcLine::Cached(line.min(cached_bitmap.height() - 1));
        }
        if let Some(decoder) = &mut lines.decoder {
            return if decoder.get_scanline(line).is_empty() {
                SrcLine::None
            } else {
                SrcLine::Decoder
            };
        }
        let span = self.stream_acc.get_span();
        // A `uint32_t` product.
        let start = (line as u32).wrapping_mul(src_pitch) as usize;
        if span.len() as u32 as usize <= start {
            return SrcLine::None;
        }
        let remaining_bytes = &span[start..];
        if remaining_bytes.len() >= src_pitch as usize {
            return SrcLine::Stream(start..start + src_pitch as usize);
        }
        // The backing store when the stream is truncated and the remaining
        // bytes count is less than `src_pitch`.
        lines.src_remainder_buf.clear();
        lines.src_remainder_buf.extend_from_slice(remaining_bytes);
        lines.src_remainder_buf.resize(src_pitch as usize, 0);
        SrcLine::Remainder
    }

    /// The rest of `CPDF_DIB::GetScanline`: converts the line, and says
    /// where the result is.
    fn translate_line(&self, lines: &mut Lines, line: i32, src_pitch: u32) -> DestLine {
        let src = self.load_src_line(lines, line, src_pitch);
        let src_pitch = src_pitch as usize;

        // The buffers are taken out while they are written, for `src_line`
        // borrows from `lines` too.
        let mut line_buf = std::mem::take(&mut lines.line_buf);
        let mut mask_buf = std::mem::take(&mut lines.mask_buf);
        let src_line = match src {
            SrcLine::Decoder | SrcLine::Remainder => lines.src_line(&src),
            _ => self.own_src_line(&src),
        };

        let dest = if src_line.is_empty() {
            if mask_buf.is_empty() {
                line_buf.fill(0);
                DestLine::Line(line_buf.len())
            } else {
                mask_buf.fill(0);
                DestLine::Mask(mask_buf.len())
            }
        } else {
            let decoder_gives_bgr = lines
                .decoder
                .as_ref()
                .is_some_and(|decoder| decoder.scanlines_are_bgr());
            match self.translate_src_line(
                src_line,
                src_pitch,
                decoder_gives_bgr,
                &mut line_buf,
                &mut mask_buf,
            ) {
                Some(dest) => dest,
                None => DestLine::Src(src, src_line.len()),
            }
        };
        lines.line_buf = line_buf;
        lines.mask_buf = mask_buf;
        match dest {
            // `src_line.first(3 * GetWidth())` of a decoder that gives BGR.
            DestLine::Src(src, len) if self.color_space.is_some() => {
                DestLine::Src(src, len.min(3 * self.width as usize))
            }
            dest => dest,
        }
    }

    /// `CPDF_DIB::GetScanline` from where it has a `src_line` that is not
    /// empty. `None`: the line is returned as it is.
    fn translate_src_line(
        &self,
        src_line: &[u8],
        src_pitch: usize,
        decoder_gives_bgr: bool,
        line_buf: &mut [u8],
        mask_buf: &mut [u8],
    ) -> Option<DestLine> {
        let width = self.width as usize;
        let bpp = self.bpc.wrapping_mul(self.components);
        let src_first = first(src_line, src_pitch);
        if bpp == 1 {
            if self.image_mask && self.default_decode {
                for (dest, src) in line_buf.iter_mut().zip(src_first) {
                    *dest = !*src;
                }
                return Some(DestLine::Line(src_pitch));
            }
            if !self.color_key {
                copy_line(line_buf, src_first);
                return Some(DestLine::Line(src_pitch));
            }
            let reset_argb = self.get_1bit_reset_value().to_le_bytes();
            let set_argb = self.get_1bit_set_value().to_le_bytes();
            let mask32 = mask_buf.as_chunks_mut::<4>().0;
            for (col, dest) in mask32.iter_mut().take(width).enumerate() {
                *dest = if get_bit_value(src_line, col) {
                    set_argb
                } else {
                    reset_argb
                };
            }
            return Some(DestLine::Mask(width * 4));
        }
        if bpp <= 8 {
            let result = if self.bpc == 8 {
                copy_line(line_buf, src_first);
                src_pitch
            } else {
                let mut src_bit_pos = 0;
                for dest in line_buf.iter_mut().take(width) {
                    let mut color_index = 0;
                    for color in 0..self.components {
                        let data = get_bits8(src_line, src_bit_pos, self.bpc);
                        color_index |= data << (color * self.bpc);
                        src_bit_pos += u64::from(self.bpc);
                    }
                    *dest = color_index as u8;
                }
                width
            };
            if !self.color_key {
                return Some(DestLine::Line(result));
            }

            let comp = self.comp_data.first().copied().unwrap_or_default();
            let dest_pixels = mask_buf.as_chunks_mut::<4>().0;
            for (index, dest) in line_buf.iter().take(width).zip(dest_pixels) {
                let [blue, green, red] = if self.palette.is_empty() {
                    [*index; 3]
                } else {
                    let argb = self
                        .palette
                        .get(usize::from(*index))
                        .copied()
                        .unwrap_or_default();
                    [fxargb_b(argb), fxargb_g(argb), fxargb_r(argb)]
                };
                let opaque = is_color_index_out_of_bounds(u32::from(*index), &comp);
                *dest = [blue, green, red, if opaque { 0xFF } else { 0 }];
            }
            return Some(DestLine::Mask(width * 4));
        }
        if self.color_key {
            // Update the mask alpha channel.
            let mask_pixels = mask_buf.as_chunks_mut::<4>().0.iter_mut().take(width);
            if self.components == 3 && self.bpc == 8 {
                for (src, dest) in src_line.as_chunks::<3>().0.iter().zip(mask_pixels) {
                    let opaque = are_color_indices_out_of_bounds(src, &self.comp_data);
                    dest[3] = if opaque { 0xFF } else { 0 };
                }
            } else {
                // General fallback path for color key masking of formats not
                // handled by optimized paths above (e.g. 16-bit grayscale).
                let mut bit_pos = 0;
                let step = u64::from(self.bpc) * self.comp_data.len() as u64;
                for dest in mask_pixels {
                    let opaque = is_pixel_color_key_range_out_of_bounds(
                        src_line,
                        bit_pos,
                        self.bpc,
                        &self.comp_data,
                    );
                    dest[3] = if opaque { 0xFF } else { 0 };
                    bit_pos += step;
                }
            }
        }
        // Ask the decoder what it did rather than re-evaluating
        // `should_decode_jpeg_to_bgr`: that predicate reads `bpc` and
        // `components`, which `create_dct_decoder` updates between its
        // attempts at creating a decoder, so it does not necessarily still
        // describe the decoder that ended up being used. A decoder may also
        // decline the request outright. When the decoder did emit B,G,R, the
        // translation below would have been the default-decode RGB-to-BGR swap
        // and nothing else, so the decoded scanline is already the result.
        let translated = if self.color_space.is_some() && !decoder_gives_bgr {
            self.translate_scanline_24bpp(line_buf, src_line);
            Some(first(line_buf, width * 3))
        } else {
            None
        };
        if !self.color_key {
            return translated.map(|line| DestLine::Line(line.len()));
        }

        let src_pixels = translated.unwrap_or(src_line).as_chunks::<3>().0;
        for (src, dest) in src_pixels
            .iter()
            .take(width)
            .zip(mask_buf.as_chunks_mut::<4>().0)
        {
            // Mask alpha channel previously set above.
            dest[..3].copy_from_slice(src);
        }
        Some(DestLine::Mask(width * 4))
    }

    /// `CPDF_DIB::TransMask`
    fn trans_mask(&self) -> bool {
        self.load_mask
            && self.group_family == Family::DeviceCMYK
            && self.family == Family::DeviceCMYK
    }

    /// `CPDF_DIB::SetMaskProperties`
    fn set_mask_properties(&mut self) {
        self.bpc = 1;
        self.components = 1;
        self.format = DibFormat::Mask1bpp;
    }

    /// `CPDF_DIB::Get1BitSetValue`
    fn get_1bit_set_value(&self) -> u32 {
        if self.comp_data.first().is_some_and(|c| c.color_key_max == 1) {
            return 0x00000000;
        }
        self.palette.get(1).copied().unwrap_or(0xFFFFFFFF)
    }

    /// `CPDF_DIB::Get1BitResetValue`
    fn get_1bit_reset_value(&self) -> u32 {
        if self.comp_data.first().is_some_and(|c| c.color_key_min == 0) {
            return 0x00000000;
        }
        self.palette.first().copied().unwrap_or(0xFF000000)
    }
}

impl DIBBase for Dib {
    fn width(&self) -> i32 {
        self.width
    }

    fn height(&self) -> i32 {
        self.height
    }

    fn pitch(&self) -> u32 {
        self.pitch
    }

    fn format(&self) -> DibFormat {
        self.format
    }

    fn palette(&self) -> PaletteSpan<'_> {
        DibSpan::Plain(&self.palette)
    }

    /// `CPDF_DIB::GetScanline`. The line that was returned last must be let
    /// go before the next is asked for.
    ///
    /// A line that cannot be decoded, or that the data does not reach to, is
    /// zeros.
    fn get_scanline(&self, line: i32) -> Scanline<'_> {
        if self.bpc == 0 || line < 0 {
            return DibSpan::Plain(&[]);
        }

        let Some(src_pitch) = calculate_pitch8(self.bpc, self.components, self.width) else {
            return DibSpan::Plain(&[]);
        };

        let dest = self.translate_line(&mut self.lines.borrow_mut(), line, src_pitch);
        if let DestLine::Src(src @ (SrcLine::Cached(_) | SrcLine::Stream(_)), len) = &dest {
            return DibSpan::Plain(first(self.own_src_line(src), *len));
        }
        DibSpan::Cell(Ref::map(self.lines.borrow(), |lines| match &dest {
            DestLine::Line(len) => first(&lines.line_buf, *len),
            DestLine::Mask(len) => first(&lines.mask_buf, *len),
            DestLine::Src(src, len) => first(lines.src_line(src), *len),
        }))
    }

    /// `CPDF_DIB::SkipToScanline`
    fn skip_to_scanline(&self, line: i32, pause: Option<&mut dyn PauseIndicator>) -> bool {
        let mut lines = self.lines.borrow_mut();
        let Some(decoder) = &mut lines.decoder else {
            return false;
        };
        match pause {
            Some(pause) => decoder.skip_to_scanline(line, Some(&mut || pause.need_to_pause_now())),
            None => decoder.skip_to_scanline(line, None),
        }
    }

    /// `CPDF_DIB::GetEstimatedImageMemoryBurden`: that of what is decoded
    /// already, which is 0 for an image whose lines are decoded one by one.
    fn estimated_image_memory_burden(&self) -> usize {
        self.cached_bitmap
            .as_ref()
            .map_or(0, DIBitmap::estimated_image_memory_burden)
    }
}

#[cfg(test)]
mod tests;
