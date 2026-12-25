// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/flate/flatemodule.cpp, flatemodule.h

//! `FlateModule`: the FlateDecode and LZWDecode filters, whole and by row.
//!
//! zlib's `inflate()` is replaced by the private `inflate::ZStream`, which behaves the
//! same way as far as PDFium can tell; see that module for the small print.
//! `FlateModule::Encode` is left out with the other encoders.

mod inflate;

use crate::data_and_bytes_consumed::DataAndBytesConsumed;
use crate::fxcrt_standin::{FX_INVALID_OFFSET, calculate_pitch8, ceil_div_i32};
use crate::image_predictors::{
    PredictorType, apply_predictor, get_predictor, png_predict_line, tiff_predict_line,
};
use crate::scanlinedecoder::{ScanlineDecoder, ScanlineDecoderBase};
use inflate::{ZRet, ZStream};

/// `kMaxTotalOutSize`: 1 GiB.
const MAX_TOTAL_OUT_SIZE: u32 = 1024 * 1024 * 1024;

/// A zero-filled buffer, or `None` if there is no memory for it. (PDFium
/// aborts.)
fn try_zeroed(len: usize) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    buf.try_reserve_exact(len).ok()?;
    buf.resize(len, 0);
    Some(buf)
}

/// `FlateGetPossiblyTruncatedTotalOut`
fn flate_get_possibly_truncated_total_out(context: &ZStream) -> u32 {
    u32::try_from(context.total_out())
        .unwrap_or(u32::MAX)
        .min(MAX_TOTAL_OUT_SIZE)
}

/// `FlateGetPossiblyTruncatedTotalIn`
fn flate_get_possibly_truncated_total_in(context: &ZStream) -> u32 {
    u32::try_from(context.total_in()).unwrap_or(u32::MAX)
}

/// `FlateOutput`: decodes into `dest_span` and fills what was not written
/// with zeros. True if zlib returned `Z_OK`.
fn flate_output(context: &mut ZStream, src_buf: &[u8], dest_span: &mut [u8]) -> bool {
    let pre_pos = flate_get_possibly_truncated_total_out(context);
    let (ret, _) = context.inflate(src_buf, dest_span);

    let post_pos = flate_get_possibly_truncated_total_out(context);
    let written = (post_pos.saturating_sub(pre_pos) as usize).min(dest_span.len());
    dest_span[written..].fill(0);

    ret == ZRet::Ok
}

/// `CLZWDecoder`
struct LzwDecoder<'a> {
    src_span: &'a [u8],
    dest_buf: Vec<u8>,
    src_bit_pos: u32,
    /// Size used.
    dest_byte_pos: u32,
    stack_len: u32,
    decode_stack: Vec<u8>,
    early_change: u8,
    code_len: u8,
    current_code: u32,
    codes: Vec<u32>,
}

impl<'a> LzwDecoder<'a> {
    /// `CLZWDecoder::CLZWDecoder`
    fn new(src_span: &'a [u8], early_change: bool) -> Self {
        Self {
            src_span,
            dest_buf: Vec::new(),
            src_bit_pos: 0,
            dest_byte_pos: 0,
            stack_len: 0,
            decode_stack: vec![0; 4000],
            early_change: u8::from(early_change),
            code_len: 9,
            current_code: 0,
            codes: vec![0; 5021],
        }
    }

    /// `CLZWDecoder::GetSrcSize`
    fn get_src_size(&self) -> u32 {
        self.src_bit_pos.div_ceil(8)
    }

    /// `CLZWDecoder::TakeDestBuf`
    fn take_dest_buf(&mut self) -> Vec<u8> {
        self.dest_buf.resize(self.dest_byte_pos as usize, 0);
        std::mem::take(&mut self.dest_buf)
    }

    /// `CLZWDecoder::AddCode`
    fn add_code(&mut self, prefix_code: u32, append_char: u8) {
        if self.current_code + u32::from(self.early_change) == 4094 {
            return;
        }

        // `current_code` stays below 4094, the table has 5021 entries.
        self.codes[self.current_code as usize] = (prefix_code << 16) | u32::from(append_char);
        self.current_code += 1;
        if self.current_code + u32::from(self.early_change) == 512 - 258 {
            self.code_len = 10;
        } else if self.current_code + u32::from(self.early_change) == 1024 - 258 {
            self.code_len = 11;
        } else if self.current_code + u32::from(self.early_change) == 2048 - 258 {
            self.code_len = 12;
        }
    }

    /// `CLZWDecoder::DecodeString`
    fn decode_string(&mut self, mut code: u32) {
        loop {
            // The C++ converts to `int`: codes below 258 come out negative.
            let index = code.wrapping_sub(258) as i32;
            if index < 0 || index as u32 >= self.current_code {
                break;
            }

            let data = self.codes[index as usize];
            if self.stack_len as usize >= self.decode_stack.len() {
                return;
            }

            self.decode_stack[self.stack_len as usize] = data as u8;
            self.stack_len += 1;
            code = data >> 16;
        }
        if self.stack_len as usize >= self.decode_stack.len() {
            return;
        }

        self.decode_stack[self.stack_len as usize] = code as u8;
        self.stack_len += 1;
    }

    /// `CLZWDecoder::ExpandDestBuf`
    fn expand_dest_buf(&mut self, additional_size: usize) -> bool {
        let new_size = (self.dest_buf.len() / 2)
            .max(additional_size)
            .checked_add(self.dest_buf.len());
        let Some(new_size) = new_size else {
            self.dest_buf.clear();
            return false;
        };
        if self
            .dest_buf
            .try_reserve_exact(new_size - self.dest_buf.len())
            .is_err()
        {
            // PDFium aborts when there is no memory; give up on the stream.
            self.dest_buf.clear();
            return false;
        }

        self.dest_buf.resize(new_size, 0);
        true
    }

    /// `CLZWDecoder::Decode`
    fn decode(&mut self) -> bool {
        let mut old_code: u32 = 0xFFFF_FFFF;
        let mut last_char: u8 = 0;

        // In one PDF test set, 40% of Decode() calls did not need to realloc with
        // this size.
        self.dest_buf.resize(512, 0);
        loop {
            // 32-bit arithmetic as in the C++; a source of 512 MiB or more
            // would wrap there too.
            if u64::from(self.src_bit_pos.wrapping_add(u32::from(self.code_len)))
                > self.src_span.len() as u64 * 8
            {
                break;
            }

            let mut byte_pos = (self.src_bit_pos / 8) as usize;
            let bit_pos = self.src_bit_pos % 8;
            let mut bit_left = u32::from(self.code_len);
            let mut code: u32 = 0;
            // The check above keeps every byte read here inside the source,
            // unless the bit position wrapped; `byte` covers that.
            let byte = |pos: usize| u32::from(self.src_span.get(pos).copied().unwrap_or(0));
            if bit_pos != 0 {
                bit_left -= 8 - bit_pos;
                code = (byte(byte_pos) & ((1 << (8 - bit_pos)) - 1)) << bit_left;
                byte_pos += 1;
            }
            if bit_left < 8 {
                code |= byte(byte_pos) >> (8 - bit_left);
            } else {
                bit_left -= 8;
                code |= byte(byte_pos) << bit_left;
                byte_pos += 1;
                if bit_left != 0 {
                    code |= byte(byte_pos) >> (8 - bit_left);
                }
            }
            self.src_bit_pos = self.src_bit_pos.wrapping_add(u32::from(self.code_len));

            if code < 256 {
                if self.dest_byte_pos as usize >= self.dest_buf.len()
                    && !self.expand_dest_buf(self.dest_byte_pos as usize - self.dest_buf.len() + 1)
                {
                    return false;
                }

                self.dest_buf[self.dest_byte_pos as usize] = code as u8;
                self.dest_byte_pos += 1;
                last_char = code as u8;
                if old_code != 0xFFFF_FFFF {
                    self.add_code(old_code, last_char);
                }
                old_code = code;
                continue;
            }
            if code == 256 {
                self.code_len = 9;
                self.current_code = 0;
                old_code = 0xFFFF_FFFF;
                continue;
            }
            if code == 257 {
                break;
            }

            // Case where |code| is 258 or greater.
            if old_code == 0xFFFF_FFFF {
                return false;
            }

            self.stack_len = 0;
            if code - 258 >= self.current_code {
                if (self.stack_len as usize) < self.decode_stack.len() {
                    self.decode_stack[self.stack_len as usize] = last_char;
                    self.stack_len += 1;
                }
                self.decode_string(old_code);
            } else {
                self.decode_string(code);
            }

            let Some(required_size) = self.dest_byte_pos.checked_add(self.stack_len) else {
                return false;
            };
            let required_size = required_size as usize;
            if required_size > self.dest_buf.len()
                && !self.expand_dest_buf(required_size - self.dest_buf.len())
            {
                return false;
            }

            let stack_len = self.stack_len as usize;
            let dest_byte_pos = self.dest_byte_pos as usize;
            for (dest, src) in self.dest_buf[dest_byte_pos..dest_byte_pos + stack_len]
                .iter_mut()
                .zip(self.decode_stack[..stack_len].iter().rev())
            {
                *dest = *src;
            }
            self.dest_byte_pos += self.stack_len;
            // `decode_string` always leaves at least one byte on the stack.
            last_char = self.decode_stack[stack_len.saturating_sub(1)];
            if old_code >= 258 && old_code - 258 >= self.current_code {
                break;
            }

            self.add_code(old_code, last_char);
            old_code = code;
        }
        self.dest_byte_pos != 0
    }
}

/// `EstimateFlateUncompressBufferSize`
fn estimate_flate_uncompress_buffer_size(orig_size: u32, src_size: usize) -> u32 {
    const MAX_INITIAL_ALLOC_SIZE: u32 = 10_000_000;
    let guess_size = if orig_size != 0 {
        orig_size
    } else {
        // The C++ `checked_cast`s: a source of 2 GiB would abort.
        u32::try_from(src_size.saturating_mul(2)).unwrap_or(u32::MAX)
    };
    guess_size.min(MAX_INITIAL_ALLOC_SIZE)
}

/// `FlateUncompress`: inflates all of `src_buf`. A stream that is cut off or
/// goes wrong gives what was decoded up to there.
///
/// The C++ collects buffers of the estimated size and joins them at the end.
/// Here the one result grows by that size, which gives the same bytes; past
/// 1 GiB, where the C++ result is cut off, the rest is decoded only to find
/// where the stream ends.
fn flate_uncompress(src_buf: &[u8], orig_size: u32) -> DataAndBytesConsumed {
    let mut context = ZStream::new();

    let buf_size = estimate_flate_uncompress_buffer_size(orig_size, src_buf.len()) as usize;
    let Some(mut result) = try_zeroed(buf_size) else {
        return DataAndBytesConsumed::new(Vec::new(), 0);
    };
    let mut filled = 0;
    let mut past_limit = false;
    loop {
        let (ret, avail_buf_size) = context.inflate_contiguous(src_buf, &mut result, filled);
        if ret != ZRet::Ok || avail_buf_size != 0 {
            break;
        }
        filled = result.len();
        if filled >= MAX_TOTAL_OUT_SIZE as usize {
            past_limit = true;
            break;
        }
        if result.try_reserve_exact(buf_size).is_err() {
            // PDFium aborts when there is no memory; keep what there is.
            break;
        }
        result.resize(filled + buf_size, 0);
    }
    if past_limit {
        context.start_window(&result);
        if let Some(mut scratch) = try_zeroed(buf_size) {
            loop {
                let (ret, avail_buf_size) = context.inflate(src_buf, &mut scratch);
                if ret != ZRet::Ok || avail_buf_size != 0 {
                    break;
                }
            }
        }
    }

    // The TotalOut size returned from the library may not be big enough to
    // handle the content the library returns. We can only handle items
    // up to 4GB in size.
    let dest_size = flate_get_possibly_truncated_total_out(&context);
    let bytes_consumed = flate_get_possibly_truncated_total_in(&context);
    result.truncate(dest_size as usize);
    DataAndBytesConsumed::new(result, bytes_consumed)
}

/// `FlateScanlineDecoder`
struct FlateScanlineDecoder<S> {
    base: ScanlineDecoderBase,
    flate: Option<ZStream>,
    src_buf: S,
    scanline: Vec<u8>,
}

impl<S: AsRef<[u8]>> FlateScanlineDecoder<S> {
    /// `FlateScanlineDecoder::FlateScanlineDecoder`. `None` where the C++
    /// aborts: a pitch that does not fit in 32 bits, or no memory.
    fn new(src_span: S, width: i32, height: i32, n_comps: i32, bpc: i32) -> Option<Self> {
        let pitch = calculate_pitch8(bpc as u32, n_comps as u32, width)?;
        Some(Self {
            base: ScanlineDecoderBase::new(width, height, width, height, n_comps, bpc, pitch),
            flate: None,
            src_buf: src_span,
            scanline: try_zeroed(pitch as usize)?,
        })
    }

    /// `FlateOutput(flate_.get(), dest)`
    fn output(flate: &mut Option<ZStream>, src_buf: &S, dest: &mut [u8]) {
        match flate {
            Some(context) => {
                flate_output(context, src_buf.as_ref(), dest);
            }
            // Before the first `Rewind`: the C++ has no stream to read.
            None => dest.fill(0),
        }
    }
}

impl<S: AsRef<[u8]>> ScanlineDecoder for FlateScanlineDecoder<S> {
    fn base(&self) -> &ScanlineDecoderBase {
        &self.base
    }

    fn base_mut(&mut self) -> &mut ScanlineDecoderBase {
        &mut self.base
    }

    /// `FlateScanlineDecoder::Rewind`
    fn rewind(&mut self) -> bool {
        self.flate = Some(ZStream::new());
        true
    }

    /// `FlateScanlineDecoder::GetNextLine`
    fn get_next_line(&mut self) -> bool {
        Self::output(&mut self.flate, &self.src_buf, &mut self.scanline);
        true
    }

    fn line(&self) -> &[u8] {
        &self.scanline
    }

    /// `FlateScanlineDecoder::GetSrcOffset`
    fn get_src_offset(&mut self) -> u32 {
        self.flate
            .as_ref()
            .map_or(0, flate_get_possibly_truncated_total_in)
    }
}

/// `FlatePredictorScanlineDecoder`
struct FlatePredictorScanlineDecoder<S> {
    flate: FlateScanlineDecoder<S>,
    predictor: PredictorType,
    colors: i32,
    bits_per_component: i32,
    columns: i32,
    predict_pitch: u32,
    left_over: usize,
    last_line: Vec<u8>,
    predict_buffer: Vec<u8>,
    predict_raw: Vec<u8>,
}

impl<S: AsRef<[u8]>> FlatePredictorScanlineDecoder<S> {
    /// `FlatePredictorScanlineDecoder::FlatePredictorScanlineDecoder`
    #[allow(clippy::too_many_arguments)]
    fn new(
        src_span: S,
        width: i32,
        height: i32,
        comps: i32,
        bpc: i32,
        predictor: PredictorType,
        mut colors: i32,
        mut bits_per_component: i32,
        mut columns: i32,
    ) -> Option<Self> {
        let flate = FlateScanlineDecoder::new(src_span, width, height, comps, bpc)?;
        if bits_per_component
            .wrapping_mul(colors)
            .wrapping_mul(columns)
            == 0
        {
            bits_per_component = flate.base.bpc;
            colors = flate.base.comps;
            columns = flate.base.orig_width;
        }
        let predict_pitch = calculate_pitch8(bits_per_component as u32, colors as u32, columns)?;
        let predict_len = predict_pitch as usize;
        Some(Self {
            flate,
            predictor,
            colors,
            bits_per_component,
            columns,
            predict_pitch,
            left_over: 0,
            last_line: try_zeroed(predict_len)?,
            predict_buffer: try_zeroed(predict_len)?,
            predict_raw: try_zeroed(predict_len.checked_add(1)?)?,
        })
    }

    /// The row size and the bytes per pixel the PNG predictor works with.
    fn png_row_parameters(&self) -> (usize, u32) {
        // Same calculation as `predict_pitch`, which the constructor checked.
        let row_size = self.predict_pitch as usize;
        let bytes_per_pixel =
            ceil_div_i32(self.bits_per_component.wrapping_mul(self.colors), 8) as u32;
        (row_size, bytes_per_pixel)
    }

    /// `FlatePredictorScanlineDecoder::GetNextLineWithPredictedPitch`
    fn get_next_line_with_predicted_pitch(&mut self) {
        let predict_len = self.predict_pitch as usize;
        match self.predictor {
            PredictorType::Png => {
                let (row_size, bytes_per_pixel) = self.png_row_parameters();
                FlateScanlineDecoder::output(
                    &mut self.flate.flate,
                    &self.flate.src_buf,
                    &mut self.predict_raw,
                );
                png_predict_line(
                    &mut self.flate.scanline,
                    &self.predict_raw,
                    &self.last_line,
                    row_size,
                    bytes_per_pixel,
                );
                self.last_line
                    .copy_from_slice(&self.flate.scanline[..predict_len]);
            }
            PredictorType::Tiff => {
                FlateScanlineDecoder::output(
                    &mut self.flate.flate,
                    &self.flate.src_buf,
                    &mut self.flate.scanline,
                );
                tiff_predict_line(
                    &mut self.flate.scanline[..predict_len],
                    self.flate.base.bpc,
                    self.flate.base.comps,
                    self.flate.base.output_width,
                );
            }
            PredictorType::None => {}
        }
    }

    /// `FlatePredictorScanlineDecoder::GetNextLineWithoutPredictedPitch`
    fn get_next_line_without_predicted_pitch(&mut self) {
        let predict_len = self.predict_pitch as usize;
        let mut bytes_to_go = self.flate.base.pitch as usize;
        let read_leftover = self.left_over.min(bytes_to_go);
        if read_leftover != 0 {
            let start = predict_len - self.left_over;
            self.flate.scanline[..read_leftover]
                .copy_from_slice(&self.predict_buffer[start..start + read_leftover]);
            self.left_over -= read_leftover;
            bytes_to_go -= read_leftover;
        }
        if predict_len == 0 {
            // Cannot happen: a predicted row without bytes has the pitch of
            // the image, and is handled with the predicted pitch. The C++
            // would not come out of the loops below.
            return;
        }
        let (row_size, bytes_per_pixel) = self.png_row_parameters();
        match self.predictor {
            PredictorType::Png => {
                while bytes_to_go != 0 {
                    FlateScanlineDecoder::output(
                        &mut self.flate.flate,
                        &self.flate.src_buf,
                        &mut self.predict_raw,
                    );
                    png_predict_line(
                        &mut self.predict_buffer,
                        &self.predict_raw,
                        &self.last_line,
                        row_size,
                        bytes_per_pixel,
                    );
                    self.last_line.copy_from_slice(&self.predict_buffer);
                    bytes_to_go = self.copy_and_advance_line(bytes_to_go);
                }
            }
            PredictorType::Tiff => {
                while bytes_to_go != 0 {
                    FlateScanlineDecoder::output(
                        &mut self.flate.flate,
                        &self.flate.src_buf,
                        &mut self.predict_buffer,
                    );
                    tiff_predict_line(
                        &mut self.predict_buffer,
                        self.bits_per_component,
                        self.colors,
                        self.columns,
                    );
                    bytes_to_go = self.copy_and_advance_line(bytes_to_go);
                }
            }
            PredictorType::None => {}
        }
    }

    /// `FlatePredictorScanlineDecoder::CopyAndAdvanceLine`
    fn copy_and_advance_line(&mut self, bytes_to_go: usize) -> usize {
        let predict_len = self.predict_pitch as usize;
        let pitch = self.flate.base.pitch as usize;
        let read_bytes = predict_len.min(bytes_to_go);
        let start = pitch - bytes_to_go;
        self.flate.scanline[start..start + read_bytes]
            .copy_from_slice(&self.predict_buffer[..read_bytes]);
        self.left_over += predict_len - read_bytes;
        bytes_to_go - read_bytes
    }
}

impl<S: AsRef<[u8]>> ScanlineDecoder for FlatePredictorScanlineDecoder<S> {
    fn base(&self) -> &ScanlineDecoderBase {
        &self.flate.base
    }

    fn base_mut(&mut self) -> &mut ScanlineDecoderBase {
        &mut self.flate.base
    }

    /// `FlatePredictorScanlineDecoder::Rewind`
    fn rewind(&mut self) -> bool {
        if !self.flate.rewind() {
            return false;
        }

        self.left_over = 0;
        self.last_line.fill(0);
        true
    }

    /// `FlatePredictorScanlineDecoder::GetNextLine`
    fn get_next_line(&mut self) -> bool {
        if self.flate.base.pitch == self.predict_pitch {
            self.get_next_line_with_predicted_pitch();
        } else {
            self.get_next_line_without_predicted_pitch();
        }
        true
    }

    fn line(&self) -> &[u8] {
        &self.flate.scanline
    }

    fn get_src_offset(&mut self) -> u32 {
        self.flate.get_src_offset()
    }
}

/// `FlateModule::CreateDecoder`: a row decoder for a Flate image of `width`
/// by `height` pixels with `n_comps` components of `bpc` bits. `predictor`,
/// `colors`, `bits_per_component` and `columns` are the filter's
/// `/DecodeParms`.
///
/// `src_span` may own the data or borrow it; the decoder lives as long as it
/// does. `None` is returned where the C++ aborts: when the size of a row does
/// not fit in 32 bits, or there is no memory for a row.
#[allow(clippy::too_many_arguments)]
pub fn create_decoder<'a, S: AsRef<[u8]> + 'a>(
    src_span: S,
    width: i32,
    height: i32,
    n_comps: i32,
    bpc: i32,
    predictor: i32,
    colors: i32,
    bits_per_component: i32,
    columns: i32,
) -> Option<Box<dyn ScanlineDecoder + 'a>> {
    let predictor_type = get_predictor(predictor);
    if predictor_type == PredictorType::None {
        return Some(Box::new(FlateScanlineDecoder::new(
            src_span, width, height, n_comps, bpc,
        )?));
    }
    Some(Box::new(FlatePredictorScanlineDecoder::new(
        src_span,
        width,
        height,
        n_comps,
        bpc,
        predictor_type,
        colors,
        bits_per_component,
        columns,
    )?))
}

/// `FlateModule::FlateOrLZWDecode`: decodes a whole FlateDecode (`lzw` false)
/// or LZWDecode (`lzw` true) stream and undoes its predictor.
///
/// `early_change` is LZW's `/EarlyChange`. `estimated_size` is a guess at the
/// size of the result, 0 for none; it only sizes the first allocation.
///
/// A Flate stream that is cut off or damaged gives the data decoded before
/// that point, and `bytes_consumed` is how far the decoder read. An LZW stream
/// that cannot be decoded, and a predictor with impossible parameters, give
/// `bytes_consumed == u32::MAX` (`FX_INVALID_OFFSET`).
#[allow(clippy::too_many_arguments)]
pub fn flate_or_lzw_decode(
    lzw: bool,
    src_span: &[u8],
    early_change: bool,
    predictor: i32,
    colors: i32,
    bits_per_component: i32,
    columns: i32,
    estimated_size: u32,
) -> DataAndBytesConsumed {
    let (dest_buf, bytes_consumed) = if lzw {
        let mut decoder = LzwDecoder::new(src_span, early_change);
        if !decoder.decode() {
            return DataAndBytesConsumed::new(Vec::new(), FX_INVALID_OFFSET);
        }

        (decoder.take_dest_buf(), decoder.get_src_size())
    } else {
        let result = flate_uncompress(src_span, estimated_size);
        (result.data, result.bytes_consumed)
    };

    apply_predictor(
        dest_buf,
        predictor,
        colors,
        bits_per_component,
        columns,
        bytes_consumed,
    )
}

#[cfg(test)]
mod tests;
