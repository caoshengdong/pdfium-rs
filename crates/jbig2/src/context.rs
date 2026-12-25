// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_context.cpp, jbig2_context.h

use std::rc::Rc;

use crate::arith_decoder::{ArithCtx, ArithDecoder};
use crate::bit_stream::BitStream;
use crate::define::{
    JBIG2_MAX_EXPORT_SYMBOLS, JBIG2_MAX_NEW_SYMBOLS, JBIG2_MAX_PATTERN_INDEX,
    JBIG2_MAX_REFERRED_SEGMENT_COUNT, RegionInfo,
};
use crate::deps::{FxCodecStatus, ceil_log2};
use crate::document_context::{CompoundKey, SymbolDictCache};
use crate::grd_proc::{GrdProc, ProgressiveArithDecodeState};
use crate::grrd_proc::GrrdProc;
use crate::htrd_proc::HtrdProc;
use crate::huffman_decoder::HuffmanDecoder;
use crate::huffman_table::HuffmanTable;
use crate::image::{ComposeOp, Image};
use crate::page::PageInfo;
use crate::pdd_proc::PddProc;
use crate::sdd_proc::SddProc;
use crate::segment::{ResultType, Segment, SegmentState};
use crate::trd_proc::{Corner, IntDecoderState, TrdProc};

const MIN_SEGMENT_SIZE: u32 = 11;

/// How many bytes of bitmaps the segments of one stream may leave behind for
/// later segments together (symbols, patterns and the images of
/// intermediate regions): as much as the largest single image may take
/// (`kMaxImageBytes`). This is not in PDFium, where a stream of a few
/// kilobytes can have hundreds of segments that each keep a bitmap of that
/// size. No stream that describes a page comes near it.
const MAX_RETAINED_BYTES: usize = 1 << 28;

/// `GetHuffContextSize`
fn get_huff_context_size(val: u8) -> usize {
    match val {
        0 => 65536,
        1 => 8192,
        _ => 1024,
    }
}

/// `GetRefAggContextSize`
fn get_ref_agg_context_size(val: bool) -> usize {
    if val { 1024 } else { 8192 }
}

/// `GetComposeOp`
fn get_compose_op(flags: u8) -> ComposeOp {
    if (flags & 0x07) == 4 {
        return ComposeOp::Replace;
    }
    ComposeOp::from_bits(u32::from(flags & 0x03))
}

// Implement a very small least recently used (LRU) cache. It is very
// common for a JBIG2 dictionary to span multiple pages in a PDF file,
// and we do not want to decode the same dictionary over and over
// again. We key off of the memory location of the dictionary. The
// list keeps track of the freshness of entries, with freshest ones
// at the front. Even a tiny cache size like 2 makes a dramatic
// difference for typical JBIG2 documents.
const SYMBOL_DICT_CACHE_MAX_SIZE: usize = 2;

/// `JBig2_Result`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Jbig2Result {
    Success,
    Failure,
    EndReached,
}

/// `CJBig2_Context`: decodes the segments of an embedded JBIG2 stream, after
/// those of its global stream, onto one page.
///
/// Nothing pauses in this port: `get_first_page` decodes to the end. What
/// the C++ members `segment_` and `arith_decoder_` keep across a pause is
/// local to the functions that use it here.
pub struct Context<'a, 'c> {
    global_context: Option<Box<Context<'a, 'c>>>,
    stream: BitStream<'a>,
    segment_list: Vec<Segment>,
    page_info_list: Vec<PageInfo>,
    page: Option<Image>,
    huffman_tables: Vec<Option<Rc<HuffmanTable>>>,
    is_global: bool,
    in_page: bool,
    buf_specified: bool,
    pause_step: i32,
    processing_status: FxCodecStatus,
    gb_contexts: Vec<ArithCtx>,
    grd: Option<GrdProc<'static>>,
    offset: u32,
    ri: RegionInfo,
    /// See `MAX_RETAINED_BYTES`.
    retained_bytes: usize,
    /// Only the context of a global stream uses the cache, so only it has
    /// it, where C++ gives both a pointer.
    symbol_dict_cache: Option<&'c mut SymbolDictCache>,
    reject_large_regions_when_fuzzing: bool,
}

impl<'a, 'c> Context<'a, 'c> {
    /// `Create`
    pub fn create(
        global_span: &'a [u8],
        global_key: u64,
        src_span: &'a [u8],
        src_key: u64,
        symbol_dict_cache: &'c mut SymbolDictCache,
    ) -> Context<'a, 'c> {
        let mut result = Context::new(src_span, src_key, None, false);
        if !global_span.is_empty() {
            result.global_context = Some(Box::new(Context::new(
                global_span,
                global_key,
                Some(symbol_dict_cache),
                true,
            )));
        }
        result
    }

    fn new(
        src_span: &'a [u8],
        src_key: u64,
        symbol_dict_cache: Option<&'c mut SymbolDictCache>,
        is_global: bool,
    ) -> Self {
        Self {
            global_context: None,
            stream: BitStream::new(src_span, src_key),
            segment_list: Vec::new(),
            page_info_list: Vec::new(),
            page: None,
            huffman_tables: vec![None; HuffmanTable::NUM_HUFFMAN_TABLES],
            is_global,
            in_page: false,
            buf_specified: false,
            pause_step: 10,
            processing_status: FxCodecStatus::FrameReady,
            gb_contexts: Vec::new(),
            grd: None,
            offset: 0,
            ri: RegionInfo::default(),
            retained_bytes: 0,
            symbol_dict_cache,
            reject_large_regions_when_fuzzing: false,
        }
    }

    /// `GetProcessingStatus`
    pub fn get_processing_status(&self) -> FxCodecStatus {
        self.processing_status
    }

    /// `RejectLargeRegionsWhenFuzzing`
    pub fn reject_large_regions_when_fuzzing(&mut self) {
        self.reject_large_regions_when_fuzzing = true;
    }

    /// `DecodeSequential`
    fn decode_sequential(&mut self) -> Jbig2Result {
        if self.stream.get_byte_left() == 0 {
            return Jbig2Result::EndReached;
        }

        while self.stream.get_byte_left() >= MIN_SEGMENT_SIZE {
            let mut segment = Segment::new();
            let ret = self.parse_segment_header(&mut segment);
            if ret != Jbig2Result::Success {
                return ret;
            }
            self.offset = self.stream.get_offset();

            let ret = self.parse_segment_data(&mut segment);
            if ret == Jbig2Result::EndReached {
                return Jbig2Result::Success;
            }
            if ret != Jbig2Result::Success {
                return ret;
            }
            if segment.data_length != 0xffff_ffff {
                let Some(new_offset) = self.offset.checked_add(segment.data_length) else {
                    return Jbig2Result::Failure;
                };
                self.offset = new_offset;
                self.stream.set_offset(self.offset);
            } else {
                self.stream.add_offset(4);
            }
            // Not in PDFium: see MAX_RETAINED_BYTES.
            self.retained_bytes = self
                .retained_bytes
                .saturating_add(Self::retained_bytes_of(&segment));
            if self.retained_bytes > MAX_RETAINED_BYTES {
                return Jbig2Result::Failure;
            }
            self.segment_list.push(segment);
        }
        Jbig2Result::Success
    }

    /// The bytes of the bitmaps that a decoded segment keeps.
    fn retained_bytes_of(segment: &Segment) -> usize {
        let mut bytes = segment.image.as_ref().map_or(0, |image| image.span().len());
        if let Some(pattern_dict) = segment.pattern_dict.as_ref() {
            bytes += pattern_dict
                .hdpats
                .iter()
                .map(|image| image.span().len())
                .sum::<usize>();
        }
        if let Some(symbol_dict) = segment.symbol_dict.as_ref() {
            bytes += (0..symbol_dict.num_images())
                .filter_map(|i| symbol_dict.get_image(i))
                .map(|image| image.span().len())
                .sum::<usize>();
        }
        bytes
    }

    /// `GetFirstPage`: decodes the page into `buf`, which holds `height`
    /// rows of `stride` bytes.
    ///
    /// C++ decodes straight into the buffer; this decodes into a copy and
    /// writes it back, also when decoding fails part of the way, so that the
    /// buffer ends up with the same bytes.
    pub fn get_first_page(&mut self, buf: &mut [u8], width: i32, height: i32, stride: i32) -> bool {
        if let Some(global_context) = self.global_context.as_mut() {
            let ret = global_context.decode_sequential();
            if ret != Jbig2Result::Success {
                self.processing_status = FxCodecStatus::Error;
                return false;
            }
        }
        self.pause_step = 0;
        self.page = Some(Image::new_external(width, height, stride, buf));
        self.buf_specified = true;
        let succeeded = self.continue_decode();
        if let Some(page) = self.page.as_ref() {
            let data = page.span();
            if let Some(dest) = buf.get_mut(..data.len()) {
                dest.copy_from_slice(data);
            }
        }
        succeeded
    }

    /// `Continue`
    pub fn continue_decode(&mut self) -> bool {
        self.processing_status = FxCodecStatus::DecodeReady;
        let mut ret = Jbig2Result::Success;
        if self.pause_step == 5 {
            self.processing_status = FxCodecStatus::DecodeFinished;
            return true;
        }

        if self.pause_step <= 2 {
            ret = self.decode_sequential();
        }

        self.pause_step = 5;
        if !self.buf_specified && ret == Jbig2Result::Success {
            self.processing_status = FxCodecStatus::DecodeFinished;
            return true;
        }
        self.processing_status = if ret == Jbig2Result::Success {
            FxCodecStatus::DecodeFinished
        } else {
            FxCodecStatus::Error
        };
        ret == Jbig2Result::Success
    }

    /// `FindSegmentByNumber`
    fn find_segment_by_number(&self, number: u32) -> Option<&Segment> {
        if let Some(global_context) = self.global_context.as_ref()
            && let Some(seg) = global_context.find_segment_by_number(number)
        {
            return Some(seg);
        }
        self.segment_list.iter().find(|seg| seg.number == number)
    }

    /// The segments `segment` refers to, in order; `None` for one that is
    /// not there.
    fn referred_segments<'s>(
        &'s self,
        segment: &'s Segment,
    ) -> impl Iterator<Item = Option<&'s Segment>> + 's {
        segment
            .referred_to_segment_numbers
            .iter()
            .take(segment.referred_to_segment_count.max(0) as usize)
            .map(|&number| self.find_segment_by_number(number))
    }

    /// `FindReferredTableSegmentByIndex`
    fn find_referred_table_segment_by_index<'s>(
        &'s self,
        segment: &'s Segment,
        index: i32,
    ) -> Option<&'s Segment> {
        const TABLE_TYPE: u8 = 53;
        let mut count = 0;
        for seg in self.referred_segments(segment).flatten() {
            if seg.flags.segment_type() == TABLE_TYPE {
                if count == index {
                    return Some(seg);
                }
                count += 1;
            }
        }
        None
    }

    /// The table of the `*index`-th code table segment that `segment`
    /// refers to, as the decoders' flags select it; steps `*index`.
    fn referred_table(&self, segment: &Segment, index: &mut i32) -> Option<Rc<HuffmanTable>> {
        let seg = self.find_referred_table_segment_by_index(segment, *index);
        *index += 1;
        seg?.huffman_table.clone()
    }

    /// `ParseSegmentHeader`
    fn parse_segment_header(&mut self, segment: &mut Segment) -> Jbig2Result {
        self.try_parse_segment_header(segment)
            .map_or(Jbig2Result::Failure, |()| Jbig2Result::Success)
    }

    fn try_parse_segment_header(&mut self, segment: &mut Segment) -> Option<()> {
        segment.number = self.stream.read_integer()?;
        segment.flags.c = self.stream.read_1_byte()?;

        let mut temp = self.stream.get_cur_byte();
        if (temp >> 5) == 7 {
            segment.referred_to_segment_count = self.stream.read_integer()? as i32;
            segment.referred_to_segment_count &= 0x1fff_ffff;
            if segment.referred_to_segment_count > JBIG2_MAX_REFERRED_SEGMENT_COUNT {
                return None;
            }

            let number_of_bits_to_skip = 1 + segment.referred_to_segment_count as u32;
            self.stream.add_offset(number_of_bits_to_skip.div_ceil(8));
        } else {
            temp = self.stream.read_1_byte()?;
            segment.referred_to_segment_count = i32::from(temp >> 5);
        }
        let ssize: u8 = if segment.number > 65536 {
            4
        } else if segment.number > 256 {
            2
        } else {
            1
        };
        let psize: u8 = if segment.flags.page_association_size() {
            4
        } else {
            1
        };
        if segment.referred_to_segment_count != 0 {
            segment
                .referred_to_segment_numbers
                .reserve(segment.referred_to_segment_count as usize);
            for _ in 0..segment.referred_to_segment_count {
                let number = match ssize {
                    1 => u32::from(self.stream.read_1_byte()?),
                    2 => u32::from(self.stream.read_short_integer()?),
                    _ => self.stream.read_integer()?,
                };
                segment.referred_to_segment_numbers.push(number);
                if number >= segment.number {
                    return None;
                }
            }
        }
        if psize == 1 {
            segment.page_association = u32::from(self.stream.read_1_byte()?);
        } else {
            segment.page_association = self.stream.read_integer()?;
        }
        segment.data_length = self.stream.read_integer()?;

        segment.key = self.stream.get_key();
        segment.data_offset = self.stream.get_offset();
        segment.state = SegmentState::DataUnparsed;
        Some(())
    }

    /// `ParseSegmentData`
    fn parse_segment_data(&mut self, segment: &mut Segment) -> Jbig2Result {
        let mut ret = self.processing_parse_segment_data(segment);
        while self.processing_status == FxCodecStatus::DecodeToBeContinued
            && self.stream.get_byte_left() > 0
        {
            ret = self.processing_parse_segment_data(segment);
        }
        ret
    }

    /// `ProcessingParseSegmentData`
    fn processing_parse_segment_data(&mut self, segment: &mut Segment) -> Jbig2Result {
        match segment.flags.segment_type() {
            0 => return self.parse_symbol_dict(segment),
            4 | 6 | 7 => {
                if !self.in_page {
                    return Jbig2Result::Failure;
                }
                return self.parse_text_region(segment);
            }
            16 => return self.parse_pattern_dict(segment),
            20 | 22 | 23 => {
                if !self.in_page {
                    return Jbig2Result::Failure;
                }
                return self.parse_halftone_region(segment);
            }
            36 | 38 | 39 => {
                if !self.in_page {
                    return Jbig2Result::Failure;
                }
                return self.parse_generic_region(segment);
            }
            40 | 42 | 43 => {
                if !self.in_page {
                    return Jbig2Result::Failure;
                }
                return self.parse_generic_refinement_region(segment);
            }
            48 => {
                let Some(mut page_info) = self.parse_page_info() else {
                    return Jbig2Result::Failure;
                };
                let max_height = page_info.height == 0xffff_ffff;
                if max_height && !page_info.is_striped {
                    page_info.is_striped = true;
                }

                if !self.buf_specified {
                    let height = if max_height {
                        u32::from(page_info.max_stripe_size)
                    } else {
                        page_info.height
                    };
                    self.page = Some(Image::new(page_info.width as i32, height as i32));
                }

                match self.page.as_mut() {
                    Some(page) if page.has_data() => {
                        page.fill(page_info.default_pixel_value);
                    }
                    _ => {
                        self.processing_status = FxCodecStatus::Error;
                        return Jbig2Result::Failure;
                    }
                }
                self.page_info_list.push(page_info);
                self.in_page = true;
            }
            49 => {
                self.in_page = false;
                return Jbig2Result::EndReached;
            }
            50 => self.stream.add_offset(segment.data_length),
            51 => return Jbig2Result::EndReached,
            52 => self.stream.add_offset(segment.data_length),
            53 => return self.parse_table(segment),
            62 => self.stream.add_offset(segment.data_length),
            _ => {}
        }
        Jbig2Result::Success
    }

    /// The reading part of segment type 48 (page information, 7.4.8).
    fn parse_page_info(&mut self) -> Option<PageInfo> {
        let width = self.stream.read_integer()?;
        let height = self.stream.read_integer()?;
        let resolution_x = self.stream.read_integer()?;
        let resolution_y = self.stream.read_integer()?;
        let segment_flags = self.stream.read_1_byte()?;
        let striping_info = self.stream.read_short_integer()?;
        Some(PageInfo {
            width,
            height,
            resolution_x,
            resolution_y,
            default_pixel_value: (segment_flags & 4) != 0,
            is_striped: (striping_info & 0x8000) != 0,
            max_stripe_size: striping_info & 0x7fff,
        })
    }

    /// Grows a striped page that the region at `y` with `height` rows goes
    /// beyond, before the region is drawn on it. Only a page this context
    /// made itself grows.
    fn expand_page_for_region(&mut self, y: i32, height: i32) {
        if self.buf_specified {
            return;
        }
        let (Some(page_info), Some(page)) = (self.page_info_list.last(), self.page.as_mut()) else {
            return;
        };
        let bottom = y.wrapping_add(height);
        if page_info.is_striped && bottom > page.height() {
            page.expand(bottom, page_info.default_pixel_value);
        }
    }

    /// The symbols of the symbol dictionaries that `segment` refers to, in
    /// order: SDINSYMS and SBSYMS. `None` when a segment it refers to is
    /// not there.
    fn referred_symbols(&self, segment: &Segment) -> Option<Vec<Option<Rc<Image>>>> {
        if self.referred_segments(segment).any(|seg| seg.is_none()) {
            return None;
        }

        // `FX_SAFE_UINT32 dwNumSyms`, which C++ stops the program over when
        // it overflows.
        let mut num_syms: u32 = 0;
        for seg in self.referred_segments(segment).flatten() {
            if seg.flags.segment_type() == 0 {
                let dict = seg.symbol_dict.as_ref()?;
                num_syms = num_syms.checked_add(u32::try_from(dict.num_images()).ok()?)?;
            }
        }

        let mut symbols: Vec<Option<Rc<Image>>> = Vec::with_capacity(num_syms as usize);
        for seg in self.referred_segments(segment).flatten() {
            if seg.flags.segment_type() == 0 {
                let dict = seg.symbol_dict.as_ref()?;
                symbols.extend((0..dict.num_images()).map(|j| dict.get_image(j).cloned()));
            }
        }
        Some(symbols)
    }

    /// `ParseSymbolDict`
    fn parse_symbol_dict(&mut self, segment: &mut Segment) -> Jbig2Result {
        self.try_parse_symbol_dict(segment)
            .map_or(Jbig2Result::Failure, |()| Jbig2Result::Success)
    }

    fn try_parse_symbol_dict(&mut self, segment: &mut Segment) -> Option<()> {
        let flags = self.stream.read_short_integer()?;

        let mut symbol_dict_decoder = SddProc::new();
        symbol_dict_decoder.sdhuff = (flags & 0x0001) != 0;
        symbol_dict_decoder.sdrefagg = ((flags >> 1) & 0x0001) != 0;
        symbol_dict_decoder.sdtemplate = ((flags >> 10) & 0x0003) as u8;
        symbol_dict_decoder.sdrtemplate = ((flags >> 12) & 0x0003) != 0;
        if !symbol_dict_decoder.sdhuff {
            let count = if symbol_dict_decoder.sdtemplate == 0 {
                8
            } else {
                2
            };
            for at in symbol_dict_decoder.sdat.iter_mut().take(count) {
                *at = self.stream.read_1_byte()? as i8;
            }
        }
        if symbol_dict_decoder.sdrefagg && !symbol_dict_decoder.sdrtemplate {
            for at in symbol_dict_decoder.sdrat.iter_mut() {
                *at = self.stream.read_1_byte()? as i8;
            }
        }
        symbol_dict_decoder.sdnumexsyms = self.stream.read_integer()?;
        symbol_dict_decoder.sdnumnewsyms = self.stream.read_integer()?;
        if symbol_dict_decoder.sdnumexsyms > JBIG2_MAX_EXPORT_SYMBOLS
            || symbol_dict_decoder.sdnumnewsyms > JBIG2_MAX_NEW_SYMBOLS
        {
            return None;
        }

        let sdinsyms = self.referred_symbols(segment)?;
        symbol_dict_decoder.sdnuminsyms = sdinsyms.len() as u32;
        symbol_dict_decoder.sdinsyms = sdinsyms;
        let sdhuffdh = ((flags >> 2) & 0x0003) as u8;
        let sdhuffdw = ((flags >> 4) & 0x0003) as u8;
        if symbol_dict_decoder.sdhuff {
            if sdhuffdh == 2 || sdhuffdw == 2 {
                return None;
            }

            let mut index: i32 = 0;
            symbol_dict_decoder.sdhuffdh = Some(match sdhuffdh {
                0 => self.get_huffman_table(4)?,
                1 => self.get_huffman_table(5)?,
                _ => self.referred_table(segment, &mut index)?,
            });
            symbol_dict_decoder.sdhuffdw = Some(match sdhuffdw {
                0 => self.get_huffman_table(2)?,
                1 => self.get_huffman_table(3)?,
                _ => self.referred_table(segment, &mut index)?,
            });
            let sdhuffbmsize = ((flags >> 6) & 0x0001) as u8;
            symbol_dict_decoder.sdhuffbmsize = Some(if sdhuffbmsize == 0 {
                self.get_huffman_table(1)?
            } else {
                self.referred_table(segment, &mut index)?
            });
            if symbol_dict_decoder.sdrefagg {
                let sdhuffagginst = ((flags >> 7) & 0x0001) as u8;
                symbol_dict_decoder.sdhuffagginst = Some(if sdhuffagginst == 0 {
                    self.get_huffman_table(1)?
                } else {
                    self.referred_table(segment, &mut index)?
                });
            }
        }

        let use_gb_context = !symbol_dict_decoder.sdhuff;
        let use_gr_context = symbol_dict_decoder.sdrefagg;
        let gb_context_size = get_huff_context_size(symbol_dict_decoder.sdtemplate);
        let gr_context_size = get_ref_agg_context_size(symbol_dict_decoder.sdrtemplate);
        let mut gb_contexts: Vec<ArithCtx> = Vec::new();
        let mut gr_contexts: Vec<ArithCtx> = Vec::new();
        // The last symbol dictionary that the segment refers to.
        let lr_dict = self
            .referred_segments(segment)
            .flatten()
            .filter(|seg| seg.flags.segment_type() == 0)
            .last()
            .and_then(|seg| seg.symbol_dict.as_ref());
        if let (true, Some(lr_dict)) = ((flags & 0x0100) != 0, lr_dict) {
            if use_gb_context {
                gb_contexts = lr_dict.gb_contexts().to_vec();
                if gb_contexts.len() != gb_context_size {
                    return None;
                }
            }
            if use_gr_context {
                gr_contexts = lr_dict.gr_contexts().to_vec();
                if gr_contexts.len() != gr_context_size {
                    return None;
                }
            }
        } else {
            if use_gb_context {
                gb_contexts.resize(gb_context_size, ArithCtx::new());
            }
            if use_gr_context {
                gr_contexts.resize(gr_context_size, ArithCtx::new());
            }
        }

        let key: CompoundKey = (segment.key, segment.data_offset);
        let mut cache_hit = false;
        segment.result_type = ResultType::SymbolDictPointer;
        if self.is_global
            && key.0 != 0
            && let Some(cache) = self.symbol_dict_cache.as_deref_mut()
            && let Some(position) = cache.iter().position(|(k, _)| *k == key)
            && let Some(entry) = cache.remove(position)
        {
            segment.symbol_dict = Some(entry.1.deep_copy());
            cache.push_front(entry);
            cache_hit = true;
        }
        if !cache_hit {
            if use_gb_context {
                let symbol_dict = {
                    let mut arith_decoder = ArithDecoder::new(&mut self.stream);
                    symbol_dict_decoder.decode_arith(
                        &mut arith_decoder,
                        &mut gb_contexts,
                        &mut gr_contexts,
                    )?
                };
                segment.symbol_dict = Some(symbol_dict);

                self.stream.align_byte();
                self.stream.add_offset(2);
            } else {
                segment.symbol_dict = Some(symbol_dict_decoder.decode_huffman(
                    &mut self.stream,
                    &mut gb_contexts,
                    &mut gr_contexts,
                )?);
                self.stream.align_byte();
            }
            if self.is_global
                && let (Some(cache), Some(symbol_dict)) = (
                    self.symbol_dict_cache.as_deref_mut(),
                    segment.symbol_dict.as_ref(),
                )
            {
                let value = symbol_dict.deep_copy();
                while cache.len() >= SYMBOL_DICT_CACHE_MAX_SIZE {
                    cache.pop_back();
                }
                cache.push_front((key, value));
            }
        }
        if (flags & 0x0200) != 0 {
            let symbol_dict = segment.symbol_dict.as_mut()?;
            if use_gb_context {
                symbol_dict.set_gb_contexts(gb_contexts);
            }
            if use_gr_context {
                symbol_dict.set_gr_contexts(gr_contexts);
            }
        }
        Some(())
    }

    /// `ParseTextRegion`
    fn parse_text_region(&mut self, segment: &mut Segment) -> Jbig2Result {
        self.try_parse_text_region(segment)
            .map_or(Jbig2Result::Failure, |()| Jbig2Result::Success)
    }

    fn try_parse_text_region(&mut self, segment: &mut Segment) -> Option<()> {
        let ri = self.parse_region_info()?;
        let mut flags = self.stream.read_short_integer()?;
        if !Image::is_valid_image_size(ri.width, ri.height) {
            return None;
        }

        let mut trd = TrdProc::new();
        trd.sbw = ri.width as u32;
        trd.sbh = ri.height as u32;
        trd.sbhuff = (flags & 0x0001) != 0;
        trd.sbrefine = ((flags >> 1) & 0x0001) != 0;
        let temp = u32::from((flags >> 2) & 0x0003);
        trd.sbstrips = 1 << temp;
        trd.refcorner = Corner::from_bits(u32::from((flags >> 4) & 0x0003));
        trd.transposed = ((flags >> 6) & 0x0001) != 0;
        trd.sbcombop = ComposeOp::from_bits(u32::from((flags >> 7) & 0x0003));
        trd.sbdefpixel = ((flags >> 9) & 0x0001) != 0;
        trd.sbdsoffset = ((flags >> 10) & 0x001f) as i8;
        if trd.sbdsoffset >= 0x0010 {
            trd.sbdsoffset -= 0x0020;
        }
        trd.sbrtemplate = ((flags >> 15) & 0x0001) != 0;

        if trd.sbhuff {
            flags = self.stream.read_short_integer()?;
        }
        if trd.sbrefine && !trd.sbrtemplate {
            for at in trd.sbrat.iter_mut() {
                *at = self.stream.read_1_byte()? as i8;
            }
        }
        trd.sbnuminstances = self.stream.read_integer()?;

        // Assume each instance takes at least 0.25 bits when encoded. That means for
        // a stream of length N bytes, there can be at most 32N instances. This is a
        // conservative estimate just to sanitize the |SBNUMINSTANCES| value.
        // Use FX_SAFE_INT32 to be safe, though it should never overflow because PDFs
        // have a maximum size of roughly 11 GB.
        let max_strip_instances = i32::try_from(self.stream.get_buf_span().len())
            .ok()
            .and_then(|size| size.checked_mul(32))?;
        if trd.sbnuminstances > max_strip_instances as u32 {
            return None;
        }

        let sbsyms = self.referred_symbols(segment)?;
        trd.sbnumsyms = sbsyms.len() as u32;
        trd.sbsyms = sbsyms;

        let mut sbsymcodelen: u8 = 0;
        if trd.sbhuff {
            let sbsymcodes = self.decode_symbol_id_huffman_table(trd.sbnumsyms);
            if !sbsymcodes.is_ok() {
                return None;
            }

            self.stream.align_byte();
            trd.sbsymcodes = sbsymcodes;
        } else {
            sbsymcodelen = ceil_log2(trd.sbnumsyms);
        }

        if trd.sbhuff {
            let sbhufffs = (flags & 0x0003) as u8;
            let sbhuffds = ((flags >> 2) & 0x0003) as u8;
            let sbhuffdt = ((flags >> 4) & 0x0003) as u8;
            let sbhuffrdw = ((flags >> 6) & 0x0003) as u8;
            let sbhuffrdh = ((flags >> 8) & 0x0003) as u8;
            let sbhuffrdx = ((flags >> 10) & 0x0003) as u8;
            let sbhuffrdy = ((flags >> 12) & 0x0003) as u8;
            let sbhuffrsize = ((flags >> 14) & 0x0001) as u8;
            if sbhufffs == 2 || sbhuffrdw == 2 || sbhuffrdh == 2 || sbhuffrdx == 2 || sbhuffrdy == 2
            {
                return None;
            }
            let mut index: i32 = 0;
            trd.sbhufffs = Some(match sbhufffs {
                0 => self.get_huffman_table(6)?,
                1 => self.get_huffman_table(7)?,
                _ => self.referred_table(segment, &mut index)?,
            });
            trd.sbhuffds = Some(match sbhuffds {
                0 => self.get_huffman_table(8)?,
                1 => self.get_huffman_table(9)?,
                2 => self.get_huffman_table(10)?,
                _ => self.referred_table(segment, &mut index)?,
            });
            trd.sbhuffdt = Some(match sbhuffdt {
                0 => self.get_huffman_table(11)?,
                1 => self.get_huffman_table(12)?,
                2 => self.get_huffman_table(13)?,
                _ => self.referred_table(segment, &mut index)?,
            });
            trd.sbhuffrdw = Some(match sbhuffrdw {
                0 => self.get_huffman_table(14)?,
                1 => self.get_huffman_table(15)?,
                _ => self.referred_table(segment, &mut index)?,
            });
            trd.sbhuffrdh = Some(match sbhuffrdh {
                0 => self.get_huffman_table(14)?,
                1 => self.get_huffman_table(15)?,
                _ => self.referred_table(segment, &mut index)?,
            });
            trd.sbhuffrdx = Some(match sbhuffrdx {
                0 => self.get_huffman_table(14)?,
                1 => self.get_huffman_table(15)?,
                _ => self.referred_table(segment, &mut index)?,
            });
            trd.sbhuffrdy = Some(match sbhuffrdy {
                0 => self.get_huffman_table(14)?,
                1 => self.get_huffman_table(15)?,
                _ => self.referred_table(segment, &mut index)?,
            });
            trd.sbhuffrsize = Some(if sbhuffrsize == 0 {
                self.get_huffman_table(1)?
            } else {
                self.referred_table(segment, &mut index)?
            });
        }
        let mut gr_contexts: Vec<ArithCtx> = Vec::new();
        if trd.sbrefine {
            let size = get_ref_agg_context_size(trd.sbrtemplate);
            gr_contexts = vec![ArithCtx::new(); size];
        }
        segment.result_type = ResultType::ImagePointer;
        let image = if trd.sbhuff {
            let image = trd.decode_huffman(&mut self.stream, &mut gr_contexts)?;
            self.stream.align_byte();
            image
        } else {
            let image = {
                let mut arith_decoder = ArithDecoder::new(&mut self.stream);
                let mut ids = IntDecoderState::new(sbsymcodelen);
                trd.decode_arith(&mut arith_decoder, &mut gr_contexts, &mut ids)?
            };
            self.stream.align_byte();
            self.stream.add_offset(2);
            image
        };
        if segment.flags.segment_type() != 4 {
            self.expand_page_for_region(ri.y, ri.height);
            if let Some(page) = self.page.as_mut() {
                page.compose_from(
                    i64::from(ri.x),
                    i64::from(ri.y),
                    &image,
                    get_compose_op(ri.flags),
                );
            }
        } else {
            segment.image = Some(Rc::new(image));
        }
        Some(())
    }

    /// `ParsePatternDict`
    fn parse_pattern_dict(&mut self, segment: &mut Segment) -> Jbig2Result {
        self.try_parse_pattern_dict(segment)
            .map_or(Jbig2Result::Failure, |()| Jbig2Result::Success)
    }

    fn try_parse_pattern_dict(&mut self, segment: &mut Segment) -> Option<()> {
        let mut pdd = PddProc::new();
        let flags = self.stream.read_1_byte()?;
        pdd.hdpw = self.stream.read_1_byte()?;
        pdd.hdph = self.stream.read_1_byte()?;
        pdd.graymax = self.stream.read_integer()?;
        if pdd.graymax > JBIG2_MAX_PATTERN_INDEX {
            return None;
        }

        pdd.hdmmr = (flags & 0x01) != 0;
        pdd.hdtemplate = (flags >> 1) & 0x03;
        segment.result_type = ResultType::PatternDictPointer;
        if pdd.hdmmr {
            segment.pattern_dict = Some(Rc::from(pdd.decode_mmr(&mut self.stream)?));
            self.stream.align_byte();
        } else {
            let size = get_huff_context_size(pdd.hdtemplate);
            let mut gb_contexts = vec![ArithCtx::new(); size];
            let pattern_dict = {
                let mut arith_decoder = ArithDecoder::new(&mut self.stream);
                pdd.decode_arith(&mut arith_decoder, &mut gb_contexts)?
            };
            segment.pattern_dict = Some(Rc::from(pattern_dict));

            self.stream.align_byte();
            self.stream.add_offset(2);
        }
        Some(())
    }

    /// `ParseHalftoneRegion`
    fn parse_halftone_region(&mut self, segment: &mut Segment) -> Jbig2Result {
        self.try_parse_halftone_region(segment)
            .map_or(Jbig2Result::Failure, |()| Jbig2Result::Success)
    }

    fn try_parse_halftone_region(&mut self, segment: &mut Segment) -> Option<()> {
        let mut hrd = HtrdProc::new();
        let ri = self.parse_region_info()?;
        let flags = self.stream.read_1_byte()?;
        hrd.hgw = self.stream.read_integer()?;
        hrd.hgh = self.stream.read_integer()?;
        hrd.hgx = self.stream.read_integer()? as i32;
        hrd.hgy = self.stream.read_integer()? as i32;
        hrd.hrx = self.stream.read_short_integer()?;
        hrd.hry = self.stream.read_short_integer()?;

        if !Image::is_valid_image_size(hrd.hgw as i32, hrd.hgh as i32) {
            return None;
        }

        if !Image::is_valid_image_size(ri.width, ri.height) {
            return None;
        }

        hrd.hbw = ri.width as u32;
        hrd.hbh = ri.height as u32;
        hrd.hmmr = (flags & 0x01) != 0;
        hrd.htemplate = (flags >> 1) & 0x03;
        hrd.henableskip = ((flags >> 3) & 0x01) != 0;
        hrd.hcombop = get_compose_op(flags >> 4);
        hrd.hdefpixel = ((flags >> 7) & 0x01) != 0;
        if segment.referred_to_segment_count != 1 {
            return None;
        }

        let seg = self.find_segment_by_number(*segment.referred_to_segment_numbers.first()?)?;
        if seg.flags.segment_type() != 16 {
            return None;
        }

        let pattern_dict = seg.pattern_dict.clone()?;
        if pattern_dict.numpats == 0 {
            return None;
        }

        hrd.hnumpats = pattern_dict.numpats;
        let first_pattern = pattern_dict.hdpats.first()?;
        hrd.hpw = first_pattern.width() as u8;
        hrd.hph = first_pattern.height() as u8;
        hrd.hpats = Some(pattern_dict);
        segment.result_type = ResultType::ImagePointer;
        let image = if hrd.hmmr {
            let image = hrd.decode_mmr(&mut self.stream)?;
            self.stream.align_byte();
            image
        } else {
            let size = get_huff_context_size(hrd.htemplate);
            let mut gb_contexts = vec![ArithCtx::new(); size];
            let image = {
                let mut arith_decoder = ArithDecoder::new(&mut self.stream);
                hrd.decode_arith(&mut arith_decoder, &mut gb_contexts)?
            };

            self.stream.align_byte();
            self.stream.add_offset(2);
            image
        };
        if segment.flags.segment_type() != 20 {
            self.expand_page_for_region(ri.y, ri.height);
            if let Some(page) = self.page.as_mut() {
                page.compose_from(
                    i64::from(ri.x),
                    i64::from(ri.y),
                    &image,
                    get_compose_op(ri.flags),
                );
            }
        } else {
            segment.image = Some(Rc::new(image));
        }
        Some(())
    }

    /// The first part of `ParseGenericRegion`: the region's header, and the
    /// decoder it sets up.
    fn parse_generic_region_header(&mut self) -> Option<GrdProc<'static>> {
        let mut grd = GrdProc::new();
        self.ri = self.parse_region_info()?;
        let flags = self.stream.read_1_byte()?;
        if self.ri.height < 0 || self.ri.width < 0 {
            return None;
        }
        grd.gbw = self.ri.width as u32;
        grd.gbh = self.ri.height as u32;
        grd.mmr = (flags & 0x01) != 0;
        grd.gbtemplate = (flags >> 1) & 0x03;
        grd.tpgdon = ((flags >> 3) & 0x01) != 0;
        if !grd.mmr {
            let count = if grd.gbtemplate == 0 { 8 } else { 2 };
            for at in grd.gbat.iter_mut().take(count) {
                *at = self.stream.read_1_byte()? as i8;
            }
        }
        grd.useskip = false;
        Some(grd)
    }

    /// `ParseGenericRegion`
    fn parse_generic_region(&mut self, segment: &mut Segment) -> Jbig2Result {
        if self.grd.is_none() {
            let Some(grd) = self.parse_generic_region_header() else {
                return Jbig2Result::Failure;
            };
            self.grd = Some(grd);
        }
        let Some(grd) = self.grd.as_mut() else {
            return Jbig2Result::Failure;
        };
        segment.result_type = ResultType::ImagePointer;
        let mut image: Option<Image> = None;
        if grd.mmr {
            grd.start_decode_mmr(&mut image, &mut self.stream);
            if image.is_none() {
                self.grd = None;
                return Jbig2Result::Failure;
            }
            self.stream.align_byte();
        } else {
            if self.gb_contexts.is_empty() {
                self.gb_contexts
                    .resize(get_huff_context_size(grd.gbtemplate), ArithCtx::new());
            }

            {
                let mut arith_decoder = ArithDecoder::new(&mut self.stream);
                let mut state = ProgressiveArithDecodeState {
                    image: &mut image,
                    arith_decoder: &mut arith_decoder,
                    gb_contexts: &mut self.gb_contexts,
                };
                // Nothing pauses, so this is never "to be continued". A
                // region whose data runs out ends in an error with the rows
                // decoded so far, which are drawn on the page all the same.
                self.processing_status = grd.start_decode_arith(&mut state);
            }
            grd.finish_decode();
            self.gb_contexts.clear();
            if image.is_none() {
                self.processing_status = FxCodecStatus::Error;
                self.grd = None;
                return Jbig2Result::Failure;
            }
            self.stream.align_byte();
            self.stream.add_offset(2);
        }
        let rect = *grd.get_replace_rect();
        self.grd = None;
        if segment.flags.segment_type() != 36 {
            self.expand_page_for_region(self.ri.y, self.ri.height);
            if let (Some(page), Some(image)) = (self.page.as_mut(), image.as_ref()) {
                // `ri_.x + rect.left` is an `int` sum in C++.
                page.compose_from_with_rect(
                    i64::from(self.ri.x.wrapping_add(rect.left)),
                    i64::from(self.ri.y.wrapping_add(rect.top)),
                    image,
                    &rect,
                    get_compose_op(self.ri.flags),
                );
            }
        } else {
            segment.image = image.map(Rc::new);
        }
        Jbig2Result::Success
    }

    /// `ParseGenericRefinementRegion`
    fn parse_generic_refinement_region(&mut self, segment: &mut Segment) -> Jbig2Result {
        self.try_parse_generic_refinement_region(segment)
            .map_or(Jbig2Result::Failure, |()| Jbig2Result::Success)
    }

    fn try_parse_generic_refinement_region(&mut self, segment: &mut Segment) -> Option<()> {
        let ri = self.parse_region_info()?;
        let flags = self.stream.read_1_byte()?;
        if !Image::is_valid_image_size(ri.width, ri.height) {
            return None;
        }

        let mut grrd = GrrdProc::new();
        grrd.grw = ri.width as u32;
        grrd.grh = ri.height as u32;
        grrd.grtemplate = (flags & 0x01) != 0;
        grrd.tpgron = ((flags >> 1) & 0x01) != 0;
        if !grrd.grtemplate {
            for at in grrd.grat.iter_mut() {
                *at = self.stream.read_1_byte()? as i8;
            }
        }
        let reference: Rc<Image> = if segment.referred_to_segment_count > 0 {
            // The loop of the C++ code looks at the first segment referred
            // to every time round, so only that one counts.
            let seg = self.find_segment_by_number(*segment.referred_to_segment_numbers.first()?)?;
            if !matches!(seg.flags.segment_type(), 4 | 20 | 36 | 40) {
                return None;
            }

            seg.image.clone()?
        } else {
            Rc::new(
                self.page
                    .as_ref()?
                    .sub_image(ri.x, ri.y, ri.width, ri.height),
            )
        };
        grrd.grreference = Some(reference.as_ref());
        grrd.grreferencedx = 0;
        grrd.grreferencedy = 0;
        let size = get_ref_agg_context_size(grrd.grtemplate);
        let mut gr_contexts = vec![ArithCtx::new(); size];
        segment.result_type = ResultType::ImagePointer;
        let image = {
            let mut arith_decoder = ArithDecoder::new(&mut self.stream);
            grrd.decode(&mut arith_decoder, &mut gr_contexts)?
        };

        self.stream.align_byte();
        self.stream.add_offset(2);
        if segment.flags.segment_type() != 40 {
            self.expand_page_for_region(ri.y, ri.height);
            if let Some(page) = self.page.as_mut() {
                page.compose_from(
                    i64::from(ri.x),
                    i64::from(ri.y),
                    &image,
                    get_compose_op(ri.flags),
                );
            }
        } else {
            segment.image = Some(Rc::new(image));
        }
        Some(())
    }

    /// `ParseTable`
    fn parse_table(&mut self, segment: &mut Segment) -> Jbig2Result {
        segment.result_type = ResultType::HuffmanTablePointer;
        segment.huffman_table = None;
        let huff = HuffmanTable::new_from_stream(&mut self.stream);
        if !huff.is_ok() {
            return Jbig2Result::Failure;
        }

        segment.huffman_table = Some(Rc::new(huff));
        self.stream.align_byte();
        Jbig2Result::Success
    }

    /// `ParseRegionInfo`
    fn parse_region_info(&mut self) -> Option<RegionInfo> {
        let ri = RegionInfo {
            width: self.stream.read_integer()? as i32,
            height: self.stream.read_integer()? as i32,
            x: self.stream.read_integer()? as i32,
            y: self.stream.read_integer()? as i32,
            flags: self.stream.read_1_byte()?,
        };

        if self.reject_large_regions_when_fuzzing && (ri.width > 4096 || ri.height > 4096) {
            return None;
        }

        Some(ri)
    }

    /// `DecodeSymbolIDHuffmanTable`: a table that is not OK on failure.
    fn decode_symbol_id_huffman_table(&mut self, sbnumsyms: u32) -> HuffmanTable {
        self.try_decode_symbol_id_huffman_table(sbnumsyms)
            .unwrap_or_default()
    }

    fn try_decode_symbol_id_huffman_table(&mut self, sbnumsyms: u32) -> Option<HuffmanTable> {
        let mut runcode_lengths = [0u8; 35];
        for runcode_length in runcode_lengths.iter_mut() {
            *runcode_length = self.stream.read_n_bits(4)? as u8;
        }

        let runcode_table = HuffmanTable::new_from_prefix_lengths(&runcode_lengths);
        if !runcode_table.is_ok() {
            return None;
        }

        let sbnumsyms = i32::try_from(sbnumsyms).ok()?;
        let mut sbsymcodes = vec![0u8; sbnumsyms as usize];
        let mut run: i32 = 0;
        let mut i: i32 = 0;
        while i < sbnumsyms {
            let runcode = HuffmanDecoder::new(&mut self.stream)
                .decode_a_value(&runcode_table)
                .value()?;
            if runcode < 32 {
                *sbsymcodes.get_mut(i as usize)? = runcode as u8;
                run = 0;
            } else if runcode == 32 {
                run = self.stream.read_n_bits(2)? as i32 + 3;
            } else if runcode == 33 {
                run = self.stream.read_n_bits(3)? as i32 + 3;
            } else if runcode == 34 {
                run = self.stream.read_n_bits(7)? as i32 + 11;
            }
            if run > 0 {
                if i + run > sbnumsyms {
                    return None;
                }
                let value = if runcode == 32 && i > 0 {
                    *sbsymcodes.get(i as usize - 1)?
                } else {
                    0
                };
                sbsymcodes
                    .get_mut(i as usize..(i + run) as usize)?
                    .fill(value);
                i += run;
            } else {
                i += 1;
            }
        }
        Some(HuffmanTable::new_from_prefix_lengths(&sbsymcodes))
    }

    /// `GetHuffmanTable`: the standard table B.`idx`, made when it is first
    /// asked for.
    fn get_huffman_table(&mut self, idx: usize) -> Option<Rc<HuffmanTable>> {
        debug_assert!(idx > 0);
        debug_assert!(idx < HuffmanTable::NUM_HUFFMAN_TABLES);
        let slot = self.huffman_tables.get_mut(idx)?;
        Some(
            slot.get_or_insert_with(|| Rc::new(HuffmanTable::new_standard(idx)))
                .clone(),
        )
    }
}
