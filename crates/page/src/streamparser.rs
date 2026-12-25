// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_streamparser.cpp, cpdf_streamparser.h

//! `CPDF_StreamParser`: takes a content stream apart into operators and
//! their operands, and finds the end of an inline image.

use std::rc::Rc;

use fxcodec::scanlinedecoder::ScanlineDecoder;
use fxcrt::ByteString;
use fxcrt::extension::{
    FX_INVALID_OFFSET, fxsys_decimal_char_to_int, fxsys_hex_char_to_int, fxsys_is_hex_digit,
    fxsys_is_octal_digit,
};
use fxge::calculate_pitch::calculate_pitch8;
use parser::decode::{
    a85_decode, create_fax_decoder, flate_or_lzw_decode, hex_decode, run_length_decode,
};
use parser::utility::{
    pdf_char_is_delimiter, pdf_char_is_line_ending, pdf_char_is_numeric, pdf_char_is_other,
    pdf_char_is_whitespace, pdf_name_decode,
};
use parser::{
    Array, Boolean, Dictionary, Document, Name, Null, Number, Object, PdfString, Stream,
    SyntaxParser,
};

use crate::docpagedata::DocPageData;

/// `kMaxStringLength`
const MAX_STRING_LENGTH: usize = 32767;

/// `CPDF_StreamParser::kMaxWordLength`
const MAX_WORD_LENGTH: usize = 255;

/// `DecodeAllScanlines`: how much of its data a decoder reads for an image.
fn decode_all_scanlines(decoder: Option<Box<dyn ScanlineDecoder + '_>>) -> u32 {
    let Some(mut decoder) = decoder else {
        return FX_INVALID_OFFSET;
    };

    let ncomps = decoder.count_comps();
    let bpc = decoder.get_bpc();
    let width = decoder.get_width();
    let height = decoder.get_height();
    if width <= 0 || height <= 0 {
        return FX_INVALID_OFFSET;
    }

    let Some(size) = calculate_pitch8(bpc as u32, ncomps as u32, width) else {
        return FX_INVALID_OFFSET;
    };

    // `FX_SAFE_UINT32`
    if size.checked_mul(height as u32).unwrap_or(0) == 0 {
        return FX_INVALID_OFFSET;
    }

    for row in 0..height {
        if decoder.get_scanline(row).is_empty() {
            break;
        }
    }
    decoder.get_src_offset()
}

/// `DecodeInlineStream`: how many bytes at the start of `src_span` the data
/// of an inline image has. `decoder` should not be an abbreviation.
fn decode_inline_stream(
    src_span: &[u8],
    width: i32,
    height: i32,
    decoder: &ByteString,
    param: Option<&Dictionary>,
    orig_size: u32,
) -> u32 {
    match decoder.as_bytes() {
        b"FlateDecode" => flate_or_lzw_decode(false, src_span, param, orig_size).bytes_consumed,
        b"LZWDecode" => flate_or_lzw_decode(true, src_span, param, 0).bytes_consumed,
        b"DCTDecode" => {
            // decode_all_scanlines() only walks the image to find where its
            // stream ends; the decoded pixels are discarded and it is never
            // drawn to a device, so there is no reduced target size to decode
            // to. Pass a scale of 1 (full size). This is not ideal -- a
            // coarser decode would be faster, since the output is thrown away
            // -- but it keeps this parsing path simple and avoids relying on
            // reduced decoding consuming the exact same source bytes.
            let color_transform =
                param.is_none_or(|param| param.get_integer_for_or("ColorTransform", 1) != 0);
            decode_all_scanlines(fxcodec::jpeg::create_decoder(
                src_span,
                width as u32,
                height as u32,
                0,
                color_transform,
                1,
                false,
            ))
        }
        b"CCITTFaxDecode" => {
            decode_all_scanlines(create_fax_decoder(src_span, width, height, param))
        }
        b"ASCII85Decode" => a85_decode(src_span).bytes_consumed,
        b"ASCIIHexDecode" => hex_decode(src_span).bytes_consumed,
        b"RunLengthDecode" => run_length_decode(src_span).bytes_consumed,
        _ => FX_INVALID_OFFSET,
    }
}

/// `CPDF_StreamParser::ElementType`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementType {
    /// `kEndOfData`
    EndOfData,
    /// `kNumber`: [`get_word`](StreamParser::get_word) has it.
    Number,
    /// `kKeyword`: [`get_word`](StreamParser::get_word) has it.
    Keyword,
    /// `kName`: [`get_word`](StreamParser::get_word) has it, with the slash.
    Name,
    /// `kOther`: [`get_object`](StreamParser::get_object) has it.
    Other,
}

/// `CPDF_StreamParser`
#[derive(Debug)]
pub struct StreamParser<'a> {
    /// Current byte position within `buf`.
    pos: usize,
    /// The first `word_size` bytes are the current word.
    word_buffer: [u8; MAX_WORD_LENGTH],
    word_size: usize,
    last_obj: Option<Object>,
    buf: &'a [u8],
}

impl<'a> StreamParser<'a> {
    /// `CPDF_StreamParser(pdfium::span<const uint8_t> span)`
    pub fn new(span: &'a [u8]) -> Self {
        StreamParser {
            pos: 0,
            word_buffer: [0; MAX_WORD_LENGTH],
            word_size: 0,
            last_obj: None,
            buf: span,
        }
    }

    /// `CPDF_StreamParser::GetWord`
    pub fn get_word(&self) -> &[u8] {
        &self.word_buffer[..self.word_size]
    }

    /// `CPDF_StreamParser::GetPos`
    pub fn get_pos(&self) -> usize {
        self.pos
    }

    /// `CPDF_StreamParser::SetPos`
    pub fn set_pos(&mut self, pos: usize) {
        self.pos = pos;
    }

    /// `CPDF_StreamParser::GetObject`: the last element, if it was
    /// [`ElementType::Other`]. `None` for one that is damaged.
    pub fn get_object(&self) -> Option<&Object> {
        self.last_obj.as_ref()
    }

    /// The next byte. `None` at the end, where the position stays.
    fn next_byte(&mut self) -> Option<u8> {
        let ch = *self.buf.get(self.pos)?;
        self.pos += 1;
        Some(ch)
    }

    /// Adds a byte to the word, unless that is as long as it can get.
    fn push_to_word(&mut self, ch: u8) {
        if let Some(slot) = self.word_buffer.get_mut(self.word_size) {
            *slot = ch;
            self.word_size += 1;
        }
    }

    /// Skips white space and comments. Returns the byte after them.
    fn next_byte_after_whitespace(&mut self) -> Option<u8> {
        loop {
            let mut ch = self.next_byte()?;
            while pdf_char_is_whitespace(ch) {
                ch = self.next_byte()?;
            }

            if ch != b'%' {
                return Some(ch);
            }

            while !pdf_char_is_line_ending(self.next_byte()?) {}
        }
    }

    /// `CPDF_StreamParser::ReadInlineStream`: the stream of an inline image,
    /// after its `ID` operator, with `dict` as its dictionary; `cs_obj` is
    /// its colour space, `None` for an image mask.
    pub fn read_inline_stream(
        &mut self,
        doc: &Document,
        dict: Rc<Dictionary>,
        cs_obj: Option<&Object>,
    ) -> Option<Rc<Stream>> {
        if pdf_char_is_whitespace(*self.buf.get(self.pos)?) {
            self.pos += 1;
        }
        let stream_span = self.buf.get(self.pos..).filter(|span| !span.is_empty())?;

        let mut decoder = ByteString::new();
        let mut param_dict = None;
        if let Some(filter) = dict.get_direct_object_for("Filter") {
            if let Some(array) = filter.as_array() {
                decoder = array.get_byte_string_at(0);
                if let Some(params) = dict.get_array_for("DecodeParms") {
                    param_dict = params.get_dict_at(0);
                }
            } else {
                decoder = filter.get_string();
                param_dict = dict.get_dict_for("DecodeParms");
            }
        }
        let width = dict.get_integer_for("Width");
        let height = dict.get_integer_for("Height");
        let mut bpc = 1;
        let mut components = 1;
        if cs_obj.is_some() {
            components = DocPageData::from_document(doc)
                .and_then(|page_data| page_data.get_color_space(cs_obj, None))
                .map_or(3, |cs| cs.component_count());
            bpc = dict.get_integer_for("BitsPerComponent") as u32;
        }
        // `FX_SAFE_UINT32`, with the height as a `uint32_t`.
        let mut original_size =
            calculate_pitch8(bpc, components, width)?.checked_mul(height as u32)?;
        let actual_stream_size = if decoder.is_empty() {
            original_size = original_size.min(u32::try_from(stream_span.len()).unwrap_or(u32::MAX));
            original_size as usize
        } else {
            let decoded_size = decode_inline_stream(
                stream_span,
                width,
                height,
                &decoder,
                param_dict.as_deref(),
                original_size,
            );
            let mut stream_size = usize::try_from(i32::try_from(decoded_size).ok()?).ok()?;

            // `AutoRestorer<uint32_t> saved_position(&pos_)`
            let saved_position = self.pos;
            self.pos += stream_size;
            let found_end = loop {
                let saved_iteration_position = self.pos;
                match self.parse_next_element() {
                    ElementType::EndOfData => break false,
                    ElementType::Keyword if self.get_word() == b"EI" => break true,
                    _ => {}
                }

                stream_size += self.pos - saved_iteration_position;
            };
            self.pos = saved_position;
            if !found_end {
                return None;
            }
            stream_size
        };
        let data = stream_span.get(..actual_stream_size)?.to_vec();
        self.pos += actual_stream_size;
        dict.set_for("Length", Number::new_int(actual_stream_size as i32));
        Some(Stream::from_data(data, dict))
    }

    /// `CPDF_StreamParser::ParseNextElement`
    pub fn parse_next_element(&mut self) -> ElementType {
        self.last_obj = None;
        self.word_size = 0;
        let Some(mut ch) = self.next_byte_after_whitespace() else {
            return ElementType::EndOfData;
        };

        if pdf_char_is_delimiter(ch) && ch != b'/' {
            self.pos -= 1;
            self.last_obj = self.read_next_object(false, false, 0);
            return ElementType::Other;
        }

        let mut is_number = true;
        loop {
            self.push_to_word(ch);

            if !pdf_char_is_numeric(ch) {
                is_number = false;
            }

            let Some(next) = self.next_byte() else {
                break;
            };
            ch = next;

            if pdf_char_is_delimiter(ch) || pdf_char_is_whitespace(ch) {
                self.pos -= 1;
                break;
            }
        }

        if is_number {
            return ElementType::Number;
        }

        match self.get_word() {
            [b'/', ..] => return ElementType::Name,
            b"true" => self.last_obj = Some(Boolean::new(true).into()),
            b"null" => self.last_obj = Some(Null::new().into()),
            b"false" => self.last_obj = Some(Boolean::new(false).into()),
            _ => return ElementType::Keyword,
        }
        ElementType::Other
    }

    /// `CPDF_StreamParser::ReadNextObject`. `None` for something that is no
    /// object, and for objects that are too deep in each other.
    pub fn read_next_object(
        &mut self,
        allow_nested_array: bool,
        in_array: bool,
        recursion_level: u32,
    ) -> Option<Object> {
        // Must get the next word before returning to avoid infinite loops.
        let is_number = self.get_next_word();
        if self.word_size == 0 || recursion_level > SyntaxParser::PARSER_MAX_RECURSION_DEPTH {
            return None;
        }

        if is_number {
            return Some(Number::from_string(self.get_word()).into());
        }

        let first_char = self.word_buffer[0];
        if first_char == b'<' && self.word_size > 1 {
            let dict = Dictionary::new();
            loop {
                self.get_next_word();
                if self.word_size == 2 && self.word_buffer[0] == b'>' {
                    break;
                }

                let [b'/', key @ ..] = self.get_word() else {
                    return None;
                };

                let key = pdf_name_decode(key);
                let object = self.read_next_object(true, in_array, recursion_level + 1)?;
                dict.set_for(&key, object);
            }
            return Some(dict.into());
        }

        if first_char == b'[' {
            if !allow_nested_array && in_array {
                return None;
            }

            let array = Array::new();
            loop {
                if let Some(object) =
                    self.read_next_object(allow_nested_array, true, recursion_level + 1)
                {
                    array.append(object);
                    continue;
                }
                if self.word_size == 0 || self.word_buffer[0] == b']' {
                    break;
                }
            }
            return Some(array.into());
        }

        self.read_leaf_object()
    }

    /// `CPDF_StreamParser::ReadLeafObject`
    fn read_leaf_object(&mut self) -> Option<Object> {
        match self.get_word() {
            [b'/', name @ ..] => Some(Name::new(pdf_name_decode(name)).into()),
            [b'(', ..] => Some(PdfString::new(self.read_string()).into()),
            // The caller handled all words of `<` and more.
            [b'<', ..] => Some(PdfString::from_hex_data(&self.read_hex_string()).into()),
            b"false" => Some(Boolean::new(false).into()),
            b"true" => Some(Boolean::new(true).into()),
            b"null" => Some(Null::new().into()),
            _ => None,
        }
    }

    /// `CPDF_StreamParser::GetNextWord`: returns true if the word consists
    /// entirely of numeric characters, or if no word was read (e.g. at EOF).
    /// Returns false otherwise.
    fn get_next_word(&mut self) -> bool {
        self.word_size = 0;
        let Some(mut ch) = self.next_byte_after_whitespace() else {
            return true;
        };

        if pdf_char_is_delimiter(ch) {
            self.push_to_word(ch);
            if ch == b'/' {
                while let Some(ch) = self.next_byte() {
                    if !pdf_char_is_other(ch) && !pdf_char_is_numeric(ch) {
                        self.pos -= 1;
                        break;
                    }
                    self.push_to_word(ch);
                }
            } else if (ch == b'<' || ch == b'>') && self.buf.get(self.pos) == Some(&ch) {
                self.pos += 1;
                self.push_to_word(ch);
            }
            return false;
        }

        let mut is_number = true;
        loop {
            self.push_to_word(ch);
            if !pdf_char_is_numeric(ch) {
                is_number = false;
            }
            let Some(next) = self.next_byte() else {
                return is_number;
            };

            ch = next;
            if pdf_char_is_delimiter(ch) || pdf_char_is_whitespace(ch) {
                self.pos -= 1;
                return is_number;
            }
        }
    }

    /// `CPDF_StreamParser::ReadString`: a string after its `(`.
    fn read_string(&mut self) -> ByteString {
        /// The states of the original, which numbers them from 0.
        enum Status {
            Normal,
            /// After a backslash.
            Escape,
            /// After the first octal digit.
            Octal1(i32),
            /// After the second one.
            Octal2(i32),
            /// After a backslash and a carriage return.
            LineEnd,
        }

        let mut buf = Vec::new();
        let mut parlevel = 0_u32;
        let mut status = Status::Normal;
        // Octal codes above 255 are cut to a byte.
        while let Some(ch) = self.next_byte() {
            let octal_digit = fxsys_is_octal_digit(ch).then(|| fxsys_decimal_char_to_int(ch));
            // Statuses that do not take the byte leave it to `Normal`.
            match (&status, octal_digit) {
                (Status::Octal1(code), Some(digit)) => {
                    status = Status::Octal2(code * 8 + digit);
                    continue;
                }
                (Status::Octal2(code), Some(digit)) => {
                    buf.push((code * 8 + digit) as u8);
                    status = Status::Normal;
                    continue;
                }
                (Status::Octal1(code) | Status::Octal2(code), None) => {
                    buf.push(*code as u8);
                    status = Status::Normal;
                }
                (Status::LineEnd, _) => {
                    status = Status::Normal;
                    if ch == b'\n' {
                        continue;
                    }
                }
                (Status::Escape, Some(digit)) => {
                    status = Status::Octal1(digit);
                    continue;
                }
                (Status::Escape, None) => {
                    status = Status::Normal;
                    match ch {
                        b'\r' => status = Status::LineEnd,
                        b'\n' => {}
                        b'n' => buf.push(b'\n'),
                        b'r' => buf.push(b'\r'),
                        b't' => buf.push(b'\t'),
                        b'b' => buf.push(0x08),
                        b'f' => buf.push(0x0c),
                        _ => buf.push(ch),
                    }
                    continue;
                }
                (Status::Normal, _) => {}
            }

            match ch {
                b')' if parlevel == 0 => break,
                b')' => {
                    parlevel -= 1;
                    buf.push(ch);
                }
                b'(' => {
                    parlevel += 1;
                    buf.push(ch);
                }
                b'\\' => status = Status::Escape,
                _ => buf.push(ch),
            }
        }
        buf.truncate(MAX_STRING_LENGTH);
        buf.into()
    }

    /// `CPDF_StreamParser::ReadHexString`: a string after its `<`.
    fn read_hex_string(&mut self) -> Vec<u8> {
        let mut buf = Vec::new();
        let mut first = true;
        let mut code = 0_u8;
        while let Some(ch) = self.next_byte() {
            if ch == b'>' {
                break;
            }

            if !fxsys_is_hex_digit(ch) {
                continue;
            }

            let val = fxsys_hex_char_to_int(ch) as u8;
            if first {
                code = val * 16;
            } else {
                code += val;
                buf.push(code);
            }
            first = !first;
        }
        if !first {
            buf.push(code);
        }

        buf.truncate(MAX_STRING_LENGTH);
        buf
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{dict, int, name, test_document};

    #[test]
    fn read_hex_string() {
        // Position out of bounds.
        let mut parser = StreamParser::new(b"12ab>\0");
        parser.set_pos(6);
        assert!(parser.read_hex_string().is_empty());

        // Regular conversion.
        let mut parser = StreamParser::new(b"1A2b>abcd\0");
        assert_eq!(parser.read_hex_string(), [0x1a, 0x2b]);
        assert_eq!(parser.get_pos(), 5);

        // Missing ending >
        let mut parser = StreamParser::new(b"1A2b\0");
        assert_eq!(parser.read_hex_string(), [0x1a, 0x2b]);
        assert_eq!(parser.get_pos(), 5);

        // Uneven number of bytes.
        let mut parser = StreamParser::new(b"1A2>asdf\0");
        assert_eq!(parser.read_hex_string(), [0x1a, 0x20]);
        assert_eq!(parser.get_pos(), 4);

        let mut parser = StreamParser::new(b">\0");
        assert!(parser.read_hex_string().is_empty());
        assert_eq!(parser.get_pos(), 1);
    }

    // PDFium has no unit test for the rest of this file.

    #[test]
    fn elements() {
        let mut parser = StreamParser::new(
            b" % comment\n12 -.5 /Na#20me%x\r Tj(a)true false null [1 [2] (b)]<</A 1/B[<4>]>>q",
        );
        let mut word = |expected: ElementType| {
            assert_eq!(parser.parse_next_element(), expected);
            assert!(parser.get_object().is_none());
            parser.get_word().to_vec()
        };
        assert_eq!(word(ElementType::Number), b"12");
        assert_eq!(word(ElementType::Number), b"-.5");
        // The name is not decoded yet.
        assert_eq!(word(ElementType::Name), b"/Na#20me");
        assert_eq!(word(ElementType::Keyword), b"Tj");
        let mut object = || {
            assert_eq!(parser.parse_next_element(), ElementType::Other);
            parser.get_object().cloned().unwrap()
        };
        assert_eq!(object().get_string(), "a");
        assert_eq!(object().get_integer(), 1);
        assert!(object().is_boolean());
        assert!(object().is_null());
        // An array in an array is left out, and its end ends the outer one.
        let array = object().as_array().cloned().unwrap();
        assert_eq!(array.size(), 2);
        assert_eq!(parser.parse_next_element(), ElementType::Other);
        assert_eq!(parser.get_object().unwrap().get_string(), "b");
        assert_eq!(parser.parse_next_element(), ElementType::Other);
        assert!(parser.get_object().is_none());
        // In a dictionary an array can be anywhere.
        assert_eq!(parser.parse_next_element(), ElementType::Other);
        let dict = parser.get_object().unwrap().as_dictionary().unwrap();
        assert_eq!(dict.get_integer_for("A"), 1);
        assert_eq!(dict.get_array_for("B").unwrap().get_byte_string_at(0), "@");
        assert_eq!(parser.parse_next_element(), ElementType::Keyword);
        assert_eq!(parser.parse_next_element(), ElementType::EndOfData);
    }

    #[test]
    fn strings() {
        let read = |str: &[u8]| {
            let mut parser = StreamParser::new(str);
            let object = parser.read_next_object(false, false, 0).unwrap();
            object.get_string()
        };
        assert_eq!(read(b"(a(b)c)d"), "a(b)c");
        assert_eq!(read(b"(\\n\\r\\t\\b\\f\\(\\x)"), b"\n\r\t\x08\x0c(x");
        assert_eq!(read(b"(\\101\\60\\0618\\7)"), "A018\x07");
        assert_eq!(read(b"(\\777)"), b"\xff");
        assert_eq!(read(b"(a\\\r\nb\\\rc\\\nd)"), "abcd");
        assert_eq!(read(b"(\\5(a))"), "\x05(a)");
        assert_eq!(read(b"(open"), "open");
        // An octal code that the end cuts off is lost.
        assert_eq!(read(b"(a\\10"), "a");
        let long = [b"(".to_vec(), vec![b'x'; 40000], b")".to_vec()].concat();
        assert_eq!(read(&long).get_length(), MAX_STRING_LENGTH);
    }

    #[test]
    fn long_words_and_deep_objects() {
        let word = [b"/".to_vec(), vec![b'x'; 300]].concat();
        let mut parser = StreamParser::new(&word);
        assert_eq!(parser.parse_next_element(), ElementType::Name);
        assert_eq!(parser.get_word().len(), MAX_WORD_LENGTH);
        assert_eq!(parser.get_pos(), 301);

        let deep = b"<</A ".repeat(100_000);
        let mut parser = StreamParser::new(&deep);
        assert!(parser.read_next_object(false, false, 0).is_none());
        let deep = [b"<</A ".to_vec(), b"[".repeat(100_000)].concat();
        let mut parser = StreamParser::new(&deep);
        while parser.parse_next_element() != ElementType::EndOfData {}
    }

    #[test]
    fn inline_streams() {
        let doc = test_document();
        let read = |data: &[u8], entries, cs: Option<Object>| {
            let mut parser = StreamParser::new(data);
            let stream = parser.read_inline_stream(&doc, dict(entries), cs.as_ref())?;
            Some((stream.get_raw_size(), parser.get_pos()))
        };
        let size = |width, height| vec![("Width", int(width)), ("Height", int(height))];
        // A mask of two lines of two bytes, after one space.
        assert_eq!(read(b" abcdEI", size(9, 2), None), Some((4, 5)));
        // RGB, 8 bits.
        let mut rgb = size(1, 2);
        rgb.push(("BitsPerComponent", int(8)));
        assert_eq!(
            read(b"abcdefEI", rgb.clone(), Some(name("DeviceRGB"))),
            Some((6, 6))
        );
        // A colour space that is not known has three components.
        assert_eq!(
            read(b"abcdefEI", rgb.clone(), Some(name("None"))),
            Some((6, 6))
        );
        // Less data than there should be.
        assert_eq!(read(b"\nab", size(9, 2), None), Some((2, 3)));
        assert_eq!(read(b"\n", size(9, 2), None), None);
        assert_eq!(read(b"", size(9, 2), None), None);
        // Sizes that are too much.
        assert_eq!(read(b"abcd", size(-1, 2), None), None);
        assert_eq!(read(b"abcd", size(i32::MAX, i32::MAX), None), None);

        // With a filter the end is looked for after the data.
        let mut hex = size(8, 1);
        hex.push(("Filter", name("ASCIIHexDecode")));
        assert_eq!(read(b" 41> x EI Q", hex.clone(), None), Some((5, 6)));
        // Without `EI` there is no image.
        assert_eq!(read(b" 41> Q", hex, None), None);
        let mut unknown = size(8, 1);
        unknown.push(("Filter", name("JPXDecode")));
        assert_eq!(read(b" 41> EI", unknown, None), None);
    }
}
