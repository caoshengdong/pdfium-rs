// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/fpdf_parser_decode.cpp,
// fpdf_parser_decode.h

//! The filters of a stream, and the encodings of text strings.
//!
//! Left out: `BrotliDecode`, which PDFium only has when it is built with
//! `PDF_ENABLE_BROTLI`; without it a BrotliDecode filter is taken for an
//! image filter, as here.

use std::rc::Rc;

use fxcodec::{DataAndBytesConsumed, ScanlineDecoder};
use fxcrt::extension::{
    FX_INVALID_OFFSET, fxsys_hex_char_to_int, fxsys_int_to_two_hex_chars, fxsys_is_hex_digit,
};
use fxcrt::string::fx_utf16_encode;
use fxcrt::{ByteString, widestring};

use crate::array::Array;
use crate::dictionary::Dictionary;
use crate::object::{Object, to_array, to_dictionary};
use crate::utility::pdf_char_is_line_ending;

/// `kMaxStreamSize`
const MAX_STREAM_SIZE: u32 = 20 * 1024 * 1024;

/// `GetA85Result`
#[inline]
fn get_a85_result(res: u32, i: usize) -> u8 {
    // `pdfium::truncated_cast<uint8_t>`
    (res >> ((3 - i) * 8)) as u8
}

/// `kPDFDocEncoding`: indexed by 8-bit char code, contains unicode code
/// points.
#[rustfmt::skip]
pub const PDF_DOC_ENCODING: [u16; 256] = [
    0x0000, 0x0001, 0x0002, 0x0003, 0x0004, 0x0005, 0x0006, 0x0007, 0x0008,
    0x0009, 0x000a, 0x000b, 0x000c, 0x000d, 0x000e, 0x000f, 0x0010, 0x0011,
    0x0012, 0x0013, 0x0014, 0x0015, 0x0016, 0x0017, 0x02d8, 0x02c7, 0x02c6,
    0x02d9, 0x02dd, 0x02db, 0x02da, 0x02dc, 0x0020, 0x0021, 0x0022, 0x0023,
    0x0024, 0x0025, 0x0026, 0x0027, 0x0028, 0x0029, 0x002a, 0x002b, 0x002c,
    0x002d, 0x002e, 0x002f, 0x0030, 0x0031, 0x0032, 0x0033, 0x0034, 0x0035,
    0x0036, 0x0037, 0x0038, 0x0039, 0x003a, 0x003b, 0x003c, 0x003d, 0x003e,
    0x003f, 0x0040, 0x0041, 0x0042, 0x0043, 0x0044, 0x0045, 0x0046, 0x0047,
    0x0048, 0x0049, 0x004a, 0x004b, 0x004c, 0x004d, 0x004e, 0x004f, 0x0050,
    0x0051, 0x0052, 0x0053, 0x0054, 0x0055, 0x0056, 0x0057, 0x0058, 0x0059,
    0x005a, 0x005b, 0x005c, 0x005d, 0x005e, 0x005f, 0x0060, 0x0061, 0x0062,
    0x0063, 0x0064, 0x0065, 0x0066, 0x0067, 0x0068, 0x0069, 0x006a, 0x006b,
    0x006c, 0x006d, 0x006e, 0x006f, 0x0070, 0x0071, 0x0072, 0x0073, 0x0074,
    0x0075, 0x0076, 0x0077, 0x0078, 0x0079, 0x007a, 0x007b, 0x007c, 0x007d,
    0x007e, 0x0000, 0x2022, 0x2020, 0x2021, 0x2026, 0x2014, 0x2013, 0x0192,
    0x2044, 0x2039, 0x203a, 0x2212, 0x2030, 0x201e, 0x201c, 0x201d, 0x2018,
    0x2019, 0x201a, 0x2122, 0xfb01, 0xfb02, 0x0141, 0x0152, 0x0160, 0x0178,
    0x017d, 0x0131, 0x0142, 0x0153, 0x0161, 0x017e, 0x0000, 0x20ac, 0x00a1,
    0x00a2, 0x00a3, 0x00a4, 0x00a5, 0x00a6, 0x00a7, 0x00a8, 0x00a9, 0x00aa,
    0x00ab, 0x00ac, 0x0000, 0x00ae, 0x00af, 0x00b0, 0x00b1, 0x00b2, 0x00b3,
    0x00b4, 0x00b5, 0x00b6, 0x00b7, 0x00b8, 0x00b9, 0x00ba, 0x00bb, 0x00bc,
    0x00bd, 0x00be, 0x00bf, 0x00c0, 0x00c1, 0x00c2, 0x00c3, 0x00c4, 0x00c5,
    0x00c6, 0x00c7, 0x00c8, 0x00c9, 0x00ca, 0x00cb, 0x00cc, 0x00cd, 0x00ce,
    0x00cf, 0x00d0, 0x00d1, 0x00d2, 0x00d3, 0x00d4, 0x00d5, 0x00d6, 0x00d7,
    0x00d8, 0x00d9, 0x00da, 0x00db, 0x00dc, 0x00dd, 0x00de, 0x00df, 0x00e0,
    0x00e1, 0x00e2, 0x00e3, 0x00e4, 0x00e5, 0x00e6, 0x00e7, 0x00e8, 0x00e9,
    0x00ea, 0x00eb, 0x00ec, 0x00ed, 0x00ee, 0x00ef, 0x00f0, 0x00f1, 0x00f2,
    0x00f3, 0x00f4, 0x00f5, 0x00f6, 0x00f7, 0x00f8, 0x00f9, 0x00fa, 0x00fb,
    0x00fc, 0x00fd, 0x00fe, 0x00ff,
];

/// `fxcodec::DecodeParams`: the parameters of a Flate or LZW filter, from
/// ISO 32000-1:2008, table 8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeParams {
    pub predictor: i32,
    pub colors: i32,
    pub bits_per_component: i32,
    pub columns: i32,
    pub early_change: bool,
}

impl Default for DecodeParams {
    fn default() -> Self {
        DecodeParams {
            predictor: 0,
            colors: 1,
            bits_per_component: 8,
            columns: 1,
            early_change: true,
        }
    }
}

/// `ValidateDecoderPipeline`: whether the filters of a /Filter array can be
/// applied one after the other: all are names, a Crypt filter is only the
/// first, and all but the last give bytes.
pub fn validate_decoder_pipeline(decoders: &Array) -> bool {
    let count = decoders.size();
    if count == 0 {
        return true;
    }

    for i in 0..count {
        match decoders.get_direct_object_at(i) {
            Some(object) if object.is_name() => {}
            _ => return false,
        }
    }

    // Per ISO 32000-1:2008 section 7.4.10, a Crypt filter must be the first
    // filter in the pipeline.
    let mut index = 0;
    if decoders.get_byte_string_at(0) == "Crypt" {
        index += 1;
    }

    const VALID_DECODERS: [&str; 10] = [
        "FlateDecode",
        "Fl",
        "LZWDecode",
        "LZW",
        "ASCII85Decode",
        "A85",
        "ASCIIHexDecode",
        "AHx",
        "RunLengthDecode",
        "RL",
    ];

    while index < count {
        let decoder = decoders.get_byte_string_at(index);
        if decoder == "Crypt" {
            return false;
        }
        if index < count - 1 && !VALID_DECODERS.iter().any(|&valid| decoder == valid) {
            return false;
        }
        index += 1;
    }
    true
}

/// `GetAndCheckDecodeParams`: the parameters in a /DecodeParms dictionary,
/// the default values without one, and `None` if they are invalid.
pub fn get_and_check_decode_params(params: Option<&Dictionary>) -> Option<DecodeParams> {
    let mut ret = DecodeParams::default();
    let Some(params) = params else {
        return Some(ret);
    };

    ret.predictor = params.get_integer_for("Predictor");
    ret.early_change = params.get_integer_for_or("EarlyChange", 1) != 0;
    ret.colors = params.get_integer_for_or("Colors", 1);
    ret.bits_per_component = params.get_integer_for_or("BitsPerComponent", 8);
    ret.columns = params.get_integer_for_or("Columns", 1);

    if ret.colors < 0 || ret.bits_per_component < 0 || ret.columns < 0 {
        return None;
    }

    let check = ret
        .columns
        .checked_mul(ret.colors)?
        .checked_mul(ret.bits_per_component)?;
    if check > i32::MAX - 7 {
        return None;
    }

    Some(ret)
}

fn invalid_result() -> DataAndBytesConsumed {
    DataAndBytesConsumed::new(Vec::new(), FX_INVALID_OFFSET)
}

/// `A85Decode`: undoes ASCII85Decode. The decoding ends at the first byte
/// that cannot be in the encoding, and a `>` there (of the `~>` at the end)
/// is consumed.
pub fn a85_decode(src_span: &[u8]) -> DataAndBytesConsumed {
    if src_span.is_empty() {
        return DataAndBytesConsumed::new(Vec::new(), 0);
    }

    // Count legal characters and zeros.
    let mut zcount: u32 = 0;
    let mut pos: usize = 0;
    while pos < src_span.len() {
        let ch = src_span[pos];
        if ch == b'z' {
            zcount = zcount.wrapping_add(1);
        } else if !(b'!'..=b'u').contains(&ch)
            && !pdf_char_is_line_ending(ch)
            && ch != b' '
            && ch != b'\t'
        {
            break;
        }
        pos += 1;
    }
    // No content to decode.
    if pos == 0 {
        return DataAndBytesConsumed::new(Vec::new(), 0);
    }

    // Count the space needed to contain non-zero characters. The encoding
    // ratio of Ascii85 is 4:5.
    let space_for_non_zeroes = (pos as u32).wrapping_sub(zcount) / 5 * 4 + 4;
    let Some(size) = zcount
        .checked_mul(4)
        .and_then(|size| size.checked_add(space_for_non_zeroes))
    else {
        return invalid_result();
    };

    let mut dest_buf: Vec<u8> = Vec::with_capacity(size as usize);
    let mut state: usize = 0;
    let mut res: u32 = 0;
    pos = 0;
    while pos < src_span.len() {
        let ch = src_span[pos];
        pos += 1;
        if pdf_char_is_line_ending(ch) || ch == b' ' || ch == b'\t' {
            continue;
        }

        if ch == b'z' {
            dest_buf.extend_from_slice(&[0; 4]);
            state = 0;
            res = 0;
            continue;
        }

        // Check for the end or illegal character.
        if !(b'!'..=b'u').contains(&ch) {
            break;
        }

        // Unsigned arithmetic wraps, as in C++.
        res = res
            .wrapping_mul(85)
            .wrapping_add(ch as u32)
            .wrapping_sub(33);
        if state < 4 {
            state += 1;
            continue;
        }

        for i in 0..4 {
            dest_buf.push(get_a85_result(res, i));
        }
        state = 0;
        res = 0;
    }
    // Handle partial group.
    if state != 0 {
        for _ in state..5 {
            res = res.wrapping_mul(85).wrapping_add(84);
        }
        for i in 0..state - 1 {
            dest_buf.push(get_a85_result(res, i));
        }
    }
    if pos < src_span.len() && src_span[pos] == b'>' {
        pos += 1;
    }
    DataAndBytesConsumed::new(dest_buf, pos as u32)
}

/// `HexDecode`: undoes ASCIIHexDecode. Bytes that are not hex digits are
/// skipped, and a digit left over at the end is the high half of a byte.
pub fn hex_decode(src_span: &[u8]) -> DataAndBytesConsumed {
    if src_span.is_empty() {
        return DataAndBytesConsumed::new(Vec::new(), 0);
    }

    // Find the end of data.
    let end = src_span
        .iter()
        .position(|&ch| ch == b'>')
        .unwrap_or(src_span.len());

    let mut dest_buf: Vec<u8> = Vec::with_capacity(end / 2 + 1);
    let mut is_first = true;
    let mut i = 0;
    while i < src_span.len() {
        let ch = src_span[i];
        if pdf_char_is_line_ending(ch) || ch == b' ' || ch == b'\t' {
            i += 1;
            continue;
        }

        if ch == b'>' {
            i += 1;
            break;
        }

        if !fxsys_is_hex_digit(ch) {
            i += 1;
            continue;
        }

        let digit = fxsys_hex_char_to_int(ch) as u8;
        if is_first {
            dest_buf.push(digit * 16);
        } else if let Some(last) = dest_buf.last_mut() {
            *last += digit;
        }
        is_first = !is_first;
        i += 1;
    }
    DataAndBytesConsumed::new(dest_buf, i as u32)
}

/// `RunLengthDecode`: undoes RunLengthDecode. Data that is cut off is
/// filled with zeroes.
pub fn run_length_decode(src_span: &[u8]) -> DataAndBytesConsumed {
    let mut dest_size: u32 = 0;
    let mut i: usize = 0;
    while i < src_span.len() {
        if src_span[i] == 128 {
            break;
        }

        let old = dest_size;
        if src_span[i] < 128 {
            dest_size = dest_size.wrapping_add(src_span[i] as u32 + 1);
            if dest_size < old {
                return invalid_result();
            }
            i += src_span[i] as usize + 2;
        } else {
            dest_size = dest_size.wrapping_add(257 - src_span[i] as u32);
            if dest_size < old {
                return invalid_result();
            }
            i += 2;
        }
    }
    if dest_size >= MAX_STREAM_SIZE {
        return invalid_result();
    }

    let mut dest_buf = vec![0u8; dest_size as usize];
    i = 0;
    let mut dest_count: usize = 0;
    while i < src_span.len() {
        if src_span[i] == 128 {
            break;
        }

        if src_span[i] < 128 {
            let mut copy_len = src_span[i] as usize + 1;
            let buf_left = src_span.len() - i - 1;
            if buf_left < copy_len {
                // The rest of the run stays zero, as the buffer was made.
                copy_len = buf_left;
            }
            if let (Some(dest), Some(src)) = (
                dest_buf.get_mut(dest_count..dest_count + copy_len),
                src_span.get(i + 1..i + 1 + copy_len),
            ) {
                dest.copy_from_slice(src);
            }
            dest_count += src_span[i] as usize + 1;
            i += src_span[i] as usize + 2;
        } else {
            let fill = if i + 1 < src_span.len() {
                src_span[i + 1]
            } else {
                0
            };
            let fill_size = 257 - src_span[i] as usize;
            if let Some(dest) = dest_buf.get_mut(dest_count..dest_count + fill_size) {
                dest.fill(fill);
            }
            dest_count += fill_size;
            i += 2;
        }
    }
    let bytes_consumed = (i + 1).min(src_span.len());
    DataAndBytesConsumed::new(
        dest_buf,
        u32::try_from(bytes_consumed).unwrap_or(FX_INVALID_OFFSET),
    )
}

/// `CreateFaxDecoder`: a row decoder for a CCITTFaxDecode image, with the
/// parameters of its /DecodeParms.
pub fn create_fax_decoder<'a, S: AsRef<[u8]> + 'a>(
    src_span: S,
    width: i32,
    height: i32,
    params: Option<&Dictionary>,
) -> Option<Box<dyn ScanlineDecoder + 'a>> {
    let mut k = 0;
    let mut end_of_line = false;
    let mut byte_align = false;
    let mut black_is_1 = false;
    let mut columns = 1728;
    let mut rows = 0;
    if let Some(params) = params {
        k = params.get_integer_for("K");
        end_of_line = params.get_integer_for("EndOfLine") != 0;
        byte_align = params.get_integer_for("EncodedByteAlign") != 0;
        black_is_1 = params.get_integer_for("BlackIs1") != 0;
        columns = params.get_integer_for_or("Columns", 1728);
        rows = params.get_integer_for("Rows");
        if rows > u16::MAX as i32 {
            rows = 0;
        }
    }
    fxcodec::fax::create_decoder(
        src_span,
        width,
        height,
        k,
        end_of_line,
        byte_align,
        black_is_1,
        columns,
        rows,
    )
}

/// `CreateFlateDecoder`: a row decoder for a FlateDecode image, with the
/// parameters of its /DecodeParms.
pub fn create_flate_decoder<'a, S: AsRef<[u8]> + 'a>(
    src_span: S,
    width: i32,
    height: i32,
    n_comps: i32,
    bpc: i32,
    params: Option<&Dictionary>,
) -> Option<Box<dyn ScanlineDecoder + 'a>> {
    let decode_vars = get_and_check_decode_params(params)?;
    fxcodec::flate::create_decoder(
        src_span,
        width,
        height,
        n_comps,
        bpc,
        decode_vars.predictor,
        decode_vars.colors,
        decode_vars.bits_per_component,
        decode_vars.columns,
    )
}

/// `FlateOrLZWDecode`: undoes FlateDecode or LZWDecode, with the parameters
/// of its /DecodeParms.
pub fn flate_or_lzw_decode(
    use_lzw: bool,
    src_span: &[u8],
    params: Option<&Dictionary>,
    estimated_size: u32,
) -> DataAndBytesConsumed {
    let Some(decode_vars) = get_and_check_decode_params(params) else {
        return invalid_result();
    };
    fxcodec::flate::flate_or_lzw_decode(
        use_lzw,
        src_span,
        decode_vars.early_change,
        decode_vars.predictor,
        decode_vars.colors,
        decode_vars.bits_per_component,
        decode_vars.columns,
        estimated_size,
    )
}

/// `DecoderArray`: the filters of a stream in the order they are undone,
/// each with its /DecodeParms.
pub type DecoderArray = Vec<(ByteString, Option<Object>)>;

/// `GetDecoderArray`: the filters of the stream that has the dictionary
/// `dict`.
///
/// `None` if /Filter is of the wrong type or an invalid decoder pipeline. An
/// empty vector if there is no filter, or if the filter is an empty array.
pub fn get_decoder_array(dict: &Dictionary) -> Option<DecoderArray> {
    let Some(filter) = dict.get_direct_object_for("Filter") else {
        return Some(DecoderArray::new());
    };

    if !filter.is_array() && !filter.is_name() {
        return None;
    }

    let params = dict.get_direct_object_for("DecodeParms");

    let mut decoder_array = DecoderArray::new();
    if let Some(decoders) = filter.as_array() {
        if !validate_decoder_pipeline(decoders) {
            return None;
        }

        let params_array = to_array(params);
        for i in 0..decoders.size() {
            decoder_array.push((
                decoders.get_byte_string_at(i),
                params_array
                    .as_ref()
                    .and_then(|params_array| params_array.get_dict_at(i))
                    .map(Object::Dictionary),
            ));
        }
    } else {
        debug_assert!(filter.is_name());
        decoder_array.push((
            filter.get_string(),
            params
                .and_then(|params| params.get_dict())
                .map(Object::Dictionary),
        ));
    }

    Some(decoder_array)
}

/// `PDFDataDecodeResult`: what [`pdf_data_decode`] gives.
#[derive(Debug, Default)]
pub struct PdfDataDecodeResult {
    /// The data after the filters that were undone. Empty if none was.
    pub data: Vec<u8>,
    /// The image filter the decoding stopped at, by its full name
    /// (`DCTDecode`, `CCITTFaxDecode`, `JBIG2Decode`, `JPXDecode`, ...), or
    /// empty if all filters were undone.
    pub image_encoding: ByteString,
    /// The /DecodeParms of that image filter.
    pub image_params: Option<Rc<Dictionary>>,
}

/// `PDF_DataDecode`: undoes the filters of `decoder_array` on `src_span`, up
/// to the first image filter. `None` if a filter fails.
///
/// `last_estimated_size` is a guess at the size of what the last filter
/// gives, 0 for none. With `image_acc`, a FlateDecode or RunLengthDecode
/// filter that is the last one is not undone and is reported as the image
/// filter.
pub fn pdf_data_decode(
    src_span: &[u8],
    last_estimated_size: u32,
    image_acc: bool,
    decoder_array: &DecoderArray,
) -> Option<PdfDataDecodeResult> {
    let mut result = PdfDataDecodeResult::default();
    // Whether `result.data` is what the next filter reads, in place of
    // `src_span`: `last_span` in the C++.
    let mut last_is_result = false;
    let n_size = decoder_array.len();
    for (i, (decoder, param)) in decoder_array.iter().enumerate() {
        let estimated_size = if i == n_size - 1 {
            last_estimated_size
        } else {
            0
        };
        let mut decoder = decoder.clone();
        let param: Option<Rc<Dictionary>> = to_dictionary(param.clone());
        let last_span: &[u8] = if last_is_result {
            &result.data
        } else {
            src_span
        };
        if decoder == "Crypt" {
            continue;
        }
        let decode_result = if decoder == "FlateDecode" || decoder == "Fl" {
            if image_acc && i == n_size - 1 {
                result.image_encoding = ByteString::from("FlateDecode");
                result.image_params = param;
                return Some(result);
            }
            flate_or_lzw_decode(false, last_span, param.as_deref(), estimated_size)
        } else if decoder == "LZWDecode" || decoder == "LZW" {
            flate_or_lzw_decode(true, last_span, param.as_deref(), estimated_size)
        } else if decoder == "ASCII85Decode" || decoder == "A85" {
            a85_decode(last_span)
        } else if decoder == "ASCIIHexDecode" || decoder == "AHx" {
            hex_decode(last_span)
        } else if decoder == "RunLengthDecode" || decoder == "RL" {
            if image_acc && i == n_size - 1 {
                result.image_encoding = ByteString::from("RunLengthDecode");
                result.image_params = param;
                return Some(result);
            }
            run_length_decode(last_span)
        } else {
            // If we get here, assume it's an image decoder.
            if decoder == "DCT" {
                decoder = ByteString::from("DCTDecode");
            } else if decoder == "CCF" {
                decoder = ByteString::from("CCITTFaxDecode");
            }
            result.image_encoding = decoder;
            result.image_params = param;
            return Some(result);
        };
        if decode_result.bytes_consumed == FX_INVALID_OFFSET {
            return None;
        }

        result.data = decode_result.data;
        last_is_result = true;
    }

    result.image_encoding.clear();
    result.image_params = None;
    Some(result)
}

/// `StripLanguageCodes`: removes the regions between two U+001B, which are
/// language metadata that should not be in the decoded text.
fn strip_language_codes(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        // 0x001B is a begin/end marker for language metadata region that
        // should not be in the decoded text.
        if c == '\u{1b}' {
            // The loop searches for the terminating 0x001B.
            for c in chars.by_ref() {
                if c == '\u{1b}' {
                    break;
                }
            }
            continue;
        }
        result.push(c);
    }
    result
}

/// `PDF_DecodeText`: the text of a text string: UTF-16 after a byte order
/// mark `FE FF` or `FF FE`, UTF-8 after `EF BB BF`, PDFDocEncoding
/// otherwise.
///
/// Differs from PDFium where a `String` cannot hold what a `WideString`
/// can: a UTF-16 surrogate without its pair becomes U+FFFD.
pub fn pdf_decode_text(span: &[u8]) -> String {
    if span.len() >= 2
        && ((span[0] == 0xfe && span[1] == 0xff) || (span[0] == 0xff && span[1] == 0xfe))
    {
        let result = if span[0] == 0xfe {
            widestring::from_utf16be(&span[2..])
        } else {
            widestring::from_utf16le(&span[2..])
        };
        strip_language_codes(&result)
    } else if span.len() >= 3 && span[0] == 0xef && span[1] == 0xbb && span[2] == 0xbf {
        let result = widestring::from_utf8(&span[3..]);
        strip_language_codes(&result)
    } else {
        span.iter()
            .map(|&b| {
                char::from_u32(PDF_DOC_ENCODING[b as usize] as u32)
                    .unwrap_or(char::REPLACEMENT_CHARACTER)
            })
            .collect()
    }
}

/// `PDF_EncodeText`: the text as a text string: in PDFDocEncoding if all of
/// it can be, else in UTF-16BE after a byte order mark.
pub fn pdf_encode_text(str: &str) -> ByteString {
    // The length in `wchar_t`, which are code points.
    let len = str.chars().count();
    let mut result: Vec<u8> = Vec::with_capacity(len);
    for ch in str.chars() {
        let Some(code) = PDF_DOC_ENCODING
            .iter()
            .position(|&unicode| unicode as u32 == ch as u32)
        else {
            break;
        };
        result.push(code as u8);
    }
    if result.len() == len {
        return ByteString::from(result);
    }

    if len > (i32::MAX / 2 - 1) as usize {
        return ByteString::new();
    }

    let utf16 = fx_utf16_encode(str);
    // 2 bytes required per UTF-16 code unit.
    let mut dest_buf: Vec<u8> = Vec::with_capacity(utf16.len() * 2 + 2);
    dest_buf.push(0xfe);
    dest_buf.push(0xff);
    for code_unit in utf16 {
        dest_buf.extend_from_slice(&code_unit.to_be_bytes());
    }
    ByteString::from(dest_buf)
}

/// `PDF_EncodeString`: the bytes as a literal string, in parentheses.
pub fn pdf_encode_string(src: &[u8]) -> ByteString {
    let mut result: Vec<u8> = Vec::with_capacity(src.len() + 2);
    result.push(b'(');
    for &ch in src {
        if ch == 0x0a {
            result.extend_from_slice(b"\\n");
            continue;
        }
        if ch == 0x0d {
            result.extend_from_slice(b"\\r");
            continue;
        }
        if ch == b')' || ch == b'\\' || ch == b'(' {
            result.push(b'\\');
        }
        result.push(ch);
    }
    result.push(b')');
    ByteString::from(result)
}

/// `PDF_HexEncodeString`: the bytes as a hexadecimal string, in angle
/// brackets.
pub fn pdf_hex_encode_string(src: &[u8]) -> ByteString {
    let mut result: Vec<u8> = Vec::with_capacity(2 * src.len() + 2);
    result.push(b'<');
    for &ch in src {
        result.extend_from_slice(&fxsys_int_to_two_hex_chars(ch));
    }
    result.push(b'>');
    ByteString::from(result)
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/parser/fpdf_parser_decode_unittest.cpp

    use super::*;
    use crate::indirect_object_holder::IndirectObjectHolder;
    use crate::object::Name;
    use crate::reference::Reference;
    use crate::string::String as PdfString;

    /// An array of names, or of strings for the entries that start with
    /// `(`.
    fn decoders(names: &[&str]) -> Rc<Array> {
        let decoders = Array::new();
        for name in names {
            match name.strip_prefix('(') {
                Some(string) => decoders.append(PdfString::new(ByteString::from(string))),
                None => decoders.append(Name::new(*name)),
            }
        }
        decoders
    }

    #[test]
    fn parser_decode_test_validate_decoder_pipeline() {
        // Empty decoder list is always valid.
        assert!(validate_decoder_pipeline(&decoders(&[])));
        // 1 decoder is almost always valid.
        assert!(validate_decoder_pipeline(&decoders(&["FlateEncode"])));
        // 1 decoder is almost always valid, even with an unknown decoder.
        assert!(validate_decoder_pipeline(&decoders(&["FooBar"])));
        // Valid 2 decoder pipeline.
        assert!(validate_decoder_pipeline(&decoders(&["AHx", "LZWDecode"])));
        // Valid 2 decoder pipeline.
        assert!(validate_decoder_pipeline(&decoders(&[
            "ASCII85Decode",
            "ASCII85Decode"
        ])));
        // Valid 5 decoder pipeline.
        assert!(validate_decoder_pipeline(&decoders(&[
            "ASCII85Decode",
            "A85",
            "RunLengthDecode",
            "FlateDecode",
            "RL"
        ])));
        // Valid 5 decoder pipeline, with an image decoder at the end.
        assert!(validate_decoder_pipeline(&decoders(&[
            "RunLengthDecode",
            "ASCII85Decode",
            "FlateDecode",
            "LZW",
            "DCTDecode"
        ])));
        // Invalid 1 decoder pipeline due to wrong type.
        assert!(!validate_decoder_pipeline(&decoders(&["(FlateEncode"])));
        // Invalid 2 decoder pipeline, with 2 image decoders.
        assert!(!validate_decoder_pipeline(&decoders(&[
            "DCTDecode",
            "CCITTFaxDecode"
        ])));
        // Invalid 2 decoder pipeline, with 1 image decoder at the start.
        assert!(!validate_decoder_pipeline(&decoders(&[
            "DCTDecode",
            "FlateDecode"
        ])));
        // Invalid 2 decoder pipeline due to wrong type.
        assert!(!validate_decoder_pipeline(&decoders(&[
            "(AHx",
            "LZWDecode"
        ])));
        // Invalid 5 decoder pipeline.
        assert!(!validate_decoder_pipeline(&decoders(&[
            "FlateDecode",
            "FlateDecode",
            "DCTDecode",
            "FlateDecode",
            "FlateDecode"
        ])));
        // Invalid 5 decoder pipeline due to wrong type.
        assert!(!validate_decoder_pipeline(&decoders(&[
            "ASCII85Decode",
            "A85",
            "RunLengthDecode",
            "FlateDecode",
            "(RL"
        ])));
    }

    #[test]
    fn parser_decode_test_validate_decoder_pipeline_with_indirect_objects() {
        {
            // Valid 2 decoder pipeline with indirect objects.
            let objects_holder = IndirectObjectHolder::new();
            let decoder_number = objects_holder.add_indirect_object(Name::new("FlateDecode"));
            let decoders = Array::new();
            decoders.append(Reference::new(Some(&objects_holder), decoder_number));
            decoders.append(Name::new("LZW"));
            assert!(validate_decoder_pipeline(&decoders));
        }
        {
            // Valid 5 decoder pipeline with indirect objects, with an image
            // decoder at the end.
            let objects_holder = IndirectObjectHolder::new();
            let decoder_number = objects_holder.add_indirect_object(Name::new("LZW"));
            let decoders = Array::new();
            decoders.append(Name::new("RunLengthDecode"));
            decoders.append(Name::new("ASCII85Decode"));
            decoders.append(Name::new("FlateDecode"));
            decoders.append(Reference::new(Some(&objects_holder), decoder_number));
            decoders.append(Name::new("DCTDecode"));
            assert!(validate_decoder_pipeline(&decoders));
        }
        {
            // Invalid 2 decoder pipeline due to wrong type indirect object.
            let objects_holder = IndirectObjectHolder::new();
            let decoder_number =
                objects_holder.add_indirect_object(PdfString::new(ByteString::from("FlateDecode")));
            let decoders = Array::new();
            decoders.append(Reference::new(Some(&objects_holder), decoder_number));
            decoders.append(Name::new("LZW"));
            assert!(!validate_decoder_pipeline(&decoders));
        }
        {
            // Invalid 2 decoder pipeline due to invalid indirect object.
            let objects_holder = IndirectObjectHolder::new();
            let decoder_number = objects_holder.add_indirect_object(Name::new("DCTDecode"));
            let decoders = Array::new();
            decoders.append(Reference::new(Some(&objects_holder), decoder_number));
            decoders.append(Name::new("LZW"));
            assert!(!validate_decoder_pipeline(&decoders));
        }
    }

    #[test]
    fn parser_decode_test_validate_decoder_pipeline_with_crypt() {
        // Valid 1 decoder pipeline with Crypt.
        assert!(validate_decoder_pipeline(&decoders(&["Crypt"])));
        // Valid 2 decoder pipeline with Crypt first.
        assert!(validate_decoder_pipeline(&decoders(&[
            "Crypt",
            "FlateDecode"
        ])));
        // Valid 2 decoder pipeline with Crypt first and an image decoder at
        // the end.
        assert!(validate_decoder_pipeline(&decoders(&[
            "Crypt",
            "DCTDecode"
        ])));
        // Valid 4 decoder pipeline with Crypt first and an image decoder at
        // the end.
        assert!(validate_decoder_pipeline(&decoders(&[
            "Crypt",
            "ASCII85Decode",
            "FlateDecode",
            "DCTDecode"
        ])));
        // Invalid 2 decoder pipeline with Crypt at the end.
        assert!(!validate_decoder_pipeline(&decoders(&[
            "FlateDecode",
            "Crypt"
        ])));
        // Invalid 2 decoder pipeline with duplicate Crypt filters.
        assert!(!validate_decoder_pipeline(&decoders(&["Crypt", "Crypt"])));
        // Invalid 3 decoder pipeline with Crypt in the middle.
        assert!(!validate_decoder_pipeline(&decoders(&[
            "FlateDecode",
            "Crypt",
            "FlateDecode"
        ])));
        // Invalid 3 decoder pipeline with duplicate Crypt filters.
        assert!(!validate_decoder_pipeline(&decoders(&[
            "Crypt",
            "Crypt",
            "FlateDecode"
        ])));
        // Invalid 3 decoder pipeline with an image decoder in the middle
        // after Crypt.
        assert!(!validate_decoder_pipeline(&decoders(&[
            "Crypt",
            "DCTDecode",
            "FlateDecode"
        ])));
        // Invalid 3 decoder pipeline with Crypt at the end.
        assert!(!validate_decoder_pipeline(&decoders(&[
            "ASCII85Decode",
            "FlateDecode",
            "Crypt"
        ])));
        {
            // Valid 2 decoder pipeline with indirect Crypt filter first.
            let objects_holder = IndirectObjectHolder::new();
            let decoder_number = objects_holder.add_indirect_object(Name::new("Crypt"));
            let decoders = Array::new();
            decoders.append(Reference::new(Some(&objects_holder), decoder_number));
            decoders.append(Name::new("FlateDecode"));
            assert!(validate_decoder_pipeline(&decoders));
        }
        {
            // Invalid 2 decoder pipeline with indirect Crypt filter at the
            // end.
            let objects_holder = IndirectObjectHolder::new();
            let decoder_number = objects_holder.add_indirect_object(Name::new("Crypt"));
            let decoders = Array::new();
            decoders.append(Name::new("FlateDecode"));
            decoders.append(Reference::new(Some(&objects_holder), decoder_number));
            assert!(!validate_decoder_pipeline(&decoders));
        }
        // Invalid 1 decoder pipeline with Crypt string instead of name.
        assert!(!validate_decoder_pipeline(&decoders(&["(Crypt"])));
        // Invalid 2 decoder pipeline with Crypt string first.
        assert!(!validate_decoder_pipeline(&decoders(&[
            "(Crypt",
            "FlateDecode"
        ])));
    }

    #[test]
    fn parser_decode_test_get_decoder_array() {
        {
            // Treat no filter as an empty filter array.
            let dict = Dictionary::new();
            let decoder_array = get_decoder_array(&dict);
            assert!(decoder_array.unwrap().is_empty());
        }
        {
            // Wrong filter type.
            let dict = Dictionary::new();
            dict.set_for("Filter", PdfString::new(ByteString::from("RL")));
            assert!(get_decoder_array(&dict).is_none());
        }
        {
            // Filter name.
            let dict = Dictionary::new();
            dict.set_for("Filter", Name::new("RL"));
            let decoder_array = get_decoder_array(&dict).unwrap();
            assert_eq!(decoder_array.len(), 1);
            assert_eq!(decoder_array[0].0, "RL");
        }
        {
            // Empty filter array.
            let dict = Dictionary::new();
            dict.set_for("Filter", Array::new());
            let decoder_array = get_decoder_array(&dict);
            assert!(decoder_array.unwrap().is_empty());
        }
        {
            // Valid 1 element filter array.
            let dict = Dictionary::new();
            dict.set_for("Filter", decoders(&["FooBar"]));
            let decoder_array = get_decoder_array(&dict).unwrap();
            assert_eq!(decoder_array.len(), 1);
            assert_eq!(decoder_array[0].0, "FooBar");
        }
        {
            // Valid 2 element filter array.
            let dict = Dictionary::new();
            dict.set_for("Filter", decoders(&["AHx", "LZWDecode"]));
            let decoder_array = get_decoder_array(&dict).unwrap();
            assert_eq!(decoder_array.len(), 2);
            assert_eq!(decoder_array[0].0, "AHx");
            assert_eq!(decoder_array[1].0, "LZWDecode");
        }
        {
            // Invalid 2 element filter array.
            let dict = Dictionary::new();
            dict.set_for("Filter", decoders(&["DCTDecode", "CCITTFaxDecode"]));
            assert!(get_decoder_array(&dict).is_none());
        }
    }

    #[test]
    fn parser_decode_test_a85_decode() {
        let test_data: &[(&[u8], &[u8], u32)] = &[
            // Empty src string.
            (b"", b"", 0),
            // Empty content in src string.
            (b"~>", b"", 0),
            // Regular conversion.
            (b"FCfN8~>", b"test", 7),
            // End at the ending mark.
            (b"FCfN8~>FCfN8", b"test", 7),
            // Skip whitespaces.
            (b"\t F C\r\n \tf N 8 ~>", b"test", 17),
            // No ending mark.
            (b"@3B0)DJj_BF*)>@Gp#-s", b"a funny story :)", 20),
            // Non-multiple length.
            (b"12A", b"2k", 3),
            // Stop at unknown characters.
            (b"FCfN8FCfN8vw", b"testtest", 11),
        ];
        for &(input, expected, processed_size) in test_data {
            let result = a85_decode(input);
            assert_eq!(result.bytes_consumed, processed_size, "for case {input:?}");
            assert_eq!(result.data, expected, "for case {input:?}");
        }
    }

    #[test]
    fn parser_decode_test_hex_decode() {
        let test_data: &[(&[u8], &[u8], u32)] = &[
            // Empty src string.
            (b"", b"", 0),
            // Empty content in src string.
            (b">", b"", 1),
            // Only whitespaces in src string.
            (b"\t   \r\n>", b"", 7),
            // Regular conversion.
            (b"12Ac>zzz", b"\x12\xac", 5),
            // Skip whitespaces.
            (b"12 Ac\t02\r\nBF>zzz>", b"\x12\xac\x02\xbf", 13),
            // Non-multiple length.
            (b"12A>zzz", b"\x12\xa0", 4),
            // Skips unknown characters.
            (b"12tk  \tAc>zzz", b"\x12\xac", 10),
            // No ending mark.
            (b"12AcED3c3456", b"\x12\xac\xed\x3c\x34\x56", 12),
        ];
        for &(input, expected, processed_size) in test_data {
            let result = hex_decode(input);
            assert_eq!(result.bytes_consumed, processed_size, "for case {input:?}");
            assert_eq!(result.data, expected, "for case {input:?}");
        }
    }

    #[test]
    fn parser_decode_test_decode_text() {
        // Empty src string.
        assert_eq!(pdf_decode_text(b""), "");
        // ASCII text.
        assert_eq!(pdf_decode_text(b"the quick\tfox"), "the quick\tfox");
        // UTF-8 text.
        assert_eq!(
            pdf_decode_text(b"\xEF\xBB\xBF\xCC\xB0\xCC\xB1"),
            "\u{0330}\u{0331}"
        );
        // UTF-16BE text.
        assert_eq!(
            pdf_decode_text(b"\xFE\xFF\x03\x30\x03\x31"),
            "\u{0330}\u{0331}"
        );
        // More UTF-16BE text.
        assert_eq!(
            pdf_decode_text(
                b"\xFE\xFF\x7F\x51\x98\x75\x00\x20\x56\xFE\x72\x47\x00\
                  \x20\x8D\x44\x8B\xAF\x66\xF4\x59\x1A\x00\x20\x00\xBB"
            ),
            "\u{7F51}\u{9875}\u{0020}\u{56FE}\u{7247}\u{0020}\
             \u{8D44}\u{8BAF}\u{66F4}\u{591A}\u{0020}\u{00BB}"
        );
        // Supplementary UTF-8 text.
        assert_eq!(pdf_decode_text(b"\xEF\xBB\xBF\xF0\x9F\x8E\xA8"), "🎨");
        // Supplementary UTF-16BE text.
        assert_eq!(pdf_decode_text(b"\xFE\xFF\xD8\x3C\xDF\xA8"), "🎨");
    }

    // https://crbug.com/42270832
    #[test]
    fn parser_decode_test_decode_text_with_unicode_escapes() {
        assert_eq!(
            pdf_decode_text(b"\xEF\xBB\xBF\x1B\x6A\x61\x1B\x20\xE5\x8D\xB0\xE5\x88\xB7"),
            "\u{0020}\u{5370}\u{5237}"
        );
        assert_eq!(
            pdf_decode_text(b"\xFE\xFF\x00\x1B\x6A\x61\x00\x1B\x00\x20\x53\x70\x52\x37"),
            "\u{0020}\u{5370}\u{5237}"
        );
        assert_eq!(
            pdf_decode_text(b"\xFE\xFF\x00\x1B\x6A\x61\x00\x1B\x00\x20\x53\x70\x52\x37\x29"),
            "\u{0020}\u{5370}\u{5237}"
        );
        assert_eq!(
            pdf_decode_text(b"\xFE\xFF\x00\x1B\x6A\x61\x4A\x50\x00\x1B\x00\x20\x53\x70\x52\x37"),
            "\u{0020}\u{5370}\u{5237}"
        );
        assert_eq!(
            pdf_decode_text(b"\xFE\xFF\x00\x20\x00\x1B\x6A\x61\x4A\x50\x00\x1B\x52\x37"),
            "\u{0020}\u{5237}"
        );
    }

    // https://crbug.com/1001159
    #[test]
    fn parser_decode_test_decode_text_with_invalid_unicode_escapes() {
        assert_eq!(pdf_decode_text(b"\xEF\xBB\xBF\x1B\x1B"), "");
        assert_eq!(pdf_decode_text(b"\xFE\xFF\x00\x1B\x00\x1B"), "");
        assert_eq!(pdf_decode_text(b"\xFE\xFF\x00\x1B\x00\x1B\x20"), "");
        assert_eq!(pdf_decode_text(b"\xEF\xBB\xBF\x1B\x1B\x20"), "\u{0020}");
        assert_eq!(
            pdf_decode_text(b"\xFE\xFF\x00\x1B\x00\x1B\x00\x20"),
            "\u{0020}"
        );
    }

    /// PDFium keeps an unpaired surrogate as a `wchar_t`; a Rust string
    /// cannot, and has U+FFFD in its place.
    #[test]
    fn parser_decode_test_decode_text_with_unpaired_surrogates() {
        assert_eq!(pdf_decode_text(b"\xFE\xFF\xD8\x00"), "\u{FFFD}", "High");
        assert_eq!(pdf_decode_text(b"\xFE\xFF\xDC\x00"), "\u{FFFD}", "Low");
        assert_eq!(
            pdf_decode_text(b"\xFE\xFF\xD8\x00\xD8\x3C\xDF\xA8"),
            "\u{FFFD}🎨",
            "High-high"
        );
        assert_eq!(
            pdf_decode_text(b"\xFE\xFF\xD8\x3C\xDF\xA8\xDC\x00"),
            "🎨\u{FFFD}",
            "Low-low"
        );
    }

    #[test]
    fn parser_decode_test_encode_text() {
        // Empty src string.
        assert_eq!(pdf_encode_text(""), "");
        // ASCII text.
        assert_eq!(pdf_encode_text("the quick\tfox"), "the quick\tfox");
        // Unicode text.
        assert_eq!(
            pdf_encode_text("\u{0330}\u{0331}"),
            *b"\xFE\xFF\x03\x30\x03\x31"
        );
        // More Unicode text.
        assert_eq!(
            pdf_encode_text(
                "\u{7F51}\u{9875}\u{0020}\u{56FE}\u{7247}\u{0020}\
                 \u{8D44}\u{8BAF}\u{66F4}\u{591A}\u{0020}\u{00BB}"
            ),
            *b"\xFE\xFF\x7F\x51\x98\x75\x00\x20\x56\xFE\x72\x47\x00\
               \x20\x8D\x44\x8B\xAF\x66\xF4\x59\x1A\x00\x20\x00\xBB"
        );
        // Supplementary Unicode text.
        assert_eq!(pdf_encode_text("🎨"), *b"\xFE\xFF\xD8\x3C\xDF\xA8");
    }

    #[test]
    fn parser_decode_test_round_trip_text() {
        for pdf_code_point in 0..=255u8 {
            let original = ByteString::from(&[pdf_code_point][..]);
            let reencoded = pdf_encode_text(&pdf_decode_text(original.as_bytes()));
            match pdf_code_point {
                0x7F | 0x9F | 0xAD => {
                    assert_eq!(reencoded, [0u8], "PDFDocEncoding undefined");
                }
                _ => assert_eq!(reencoded, original, "PDFDocEncoding: {pdf_code_point}"),
            }
        }
    }

    /// Not in PDFium's tests: the cases of `RunLengthDecode`.
    #[test]
    fn run_length_decode_cases() {
        // A literal run, a repeated run, the end marker.
        let result = run_length_decode(&[2, b'a', b'b', b'c', 254, b'x', 128, 9]);
        assert_eq!(result.data, b"abcxxx");
        assert_eq!(result.bytes_consumed, 7);
        // A literal run that is cut off is filled with zeroes.
        let result = run_length_decode(&[3, b'a']);
        assert_eq!(result.data, [b'a', 0, 0, 0]);
        assert_eq!(result.bytes_consumed, 2);
        // A repeated run without its byte repeats zero.
        let result = run_length_decode(&[255]);
        assert_eq!(result.data, [0, 0]);
        assert_eq!(result.bytes_consumed, 1);
        assert!(run_length_decode(&[]).data.is_empty());
    }

    /// Not in PDFium's tests: where `PDF_DataDecode` stops.
    #[test]
    fn data_decode_stops_at_image_filters() {
        let decoder_array: DecoderArray = vec![
            (ByteString::from("AHx"), None),
            (ByteString::from("DCT"), None),
        ];
        let result = pdf_data_decode(b"4142>", 0, false, &decoder_array).unwrap();
        assert_eq!(result.data, b"AB");
        assert_eq!(result.image_encoding, "DCTDecode");

        let decoder_array: DecoderArray = vec![
            (ByteString::from("A85"), None),
            (ByteString::from("RL"), None),
        ];
        let result = pdf_data_decode(b"FCfN8~>", 0, true, &decoder_array).unwrap();
        assert_eq!(result.data, b"test");
        assert_eq!(result.image_encoding, "RunLengthDecode");

        let decoder_array: DecoderArray = vec![(ByteString::from("AHx"), None)];
        let result = pdf_data_decode(b"4142>", 0, false, &decoder_array).unwrap();
        assert_eq!(result.data, b"AB");
        assert!(result.image_encoding.is_empty());
    }
}
