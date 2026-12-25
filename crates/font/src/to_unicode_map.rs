// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_tounicodemap.cpp,
// cpdf_tounicodemap.h

//! The `/ToUnicode` stream of a font: from character codes to text.

use std::collections::BTreeMap;
use std::rc::Rc;

use fxcrt::extension::{fxsys_hex_char_to_int, fxsys_is_hex_digit};
use fxcrt::string::string_to_int;
use fxcrt::utf16::{SurrogatePair, is_high_surrogate, is_low_surrogate};
use parser::utility::pdf_char_is_whitespace;
use parser::{SimpleParser, Stream, StreamAcc};

use crate::cid_set::CidSet;
use crate::cid2unicode_map::Cid2UnicodeMap;
use crate::font_globals::FontGlobals;

/// `kCidLimit`
const CID_LIMIT: u32 = 0xffff;

/// `kOutOfSpecBFLimit`: per spec, bfchar and bfrange sections should have at
/// most 100 entries. Some PDFs violate this part of the spec and other PDF
/// parsers tolerate it. So set an artificially high limit that should be good
/// enough for PDFs in the wild, but not too high to prevent fuzzers from
/// slowing down fuzzing.
const OUT_OF_SPEC_BF_LIMIT: i32 = 160000;

/// What a character code is mapped to.
///
/// PDFium keeps an index into `multi_char_vec_`, marked by bit 31, for a
/// target of several characters; here the string itself is in the map. All
/// but its last character is shared by the codes of a range, whose strings
/// differ only in that one: PDFium makes up to 256 copies of a string that
/// can be as long as the file likes.
#[derive(Clone, Debug)]
enum Target {
    Single(u32),
    Multi { front: Rc<[u32]>, last: u32 },
}

/// One entry of a bfrange section that is kept until its end is seen.
enum Range<'a> {
    /// `CodeWordRange`: a target for each code, in square brackets.
    CodeWord {
        low_code: u32,
        code_words: Vec<&'a [u8]>,
    },
    /// `MultimapSingleDestRange`: consecutive characters.
    SingleDest {
        low_code: u32,
        high_code: u32,
        start_value: u32,
    },
    /// `MultimapMultiDestRange`: strings that differ in the last character.
    /// Only the first one is kept.
    MultiDest {
        low_code: u32,
        high_code: u32,
        destcode: Vec<u32>,
    },
}

/// The number of entries that a section says it has, by the word before it;
/// `None` if that cannot be.
fn expected_count(previous_word: &[u8]) -> Option<usize> {
    let raw_count = string_to_int(previous_word);
    if raw_count > OUT_OF_SPEC_BF_LIMIT {
        return None;
    }
    usize::try_from(raw_count).ok()
}

/// A `WideString` as a `String`: a surrogate pair is one `char`, a surrogate
/// that is not part of a pair is U+FFFD.
pub(crate) fn to_string(wide: &[u32]) -> String {
    let mut result = String::with_capacity(wide.len());
    let mut units = wide.iter().copied().peekable();
    while let Some(unit) = units.next() {
        let mut code_point = unit;
        if is_high_surrogate(unit)
            && let Some(low) = units.next_if(|&next| is_low_surrogate(next))
        {
            code_point = SurrogatePair::new(unit as u16, low as u16).to_code_point();
        }
        result.push(char::from_u32(code_point).unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    result
}

/// `CPDF_ToUnicodeMap`
#[derive(Clone, Debug, Default)]
pub struct ToUnicodeMap {
    /// `map_`: by character code. If a code is mapped more than once, the
    /// last mapping counts, as later map entries supersede earlier ones.
    map: BTreeMap<u32, Target>,
    /// `reverse_map_`: by character, for codes that are mapped to a single
    /// one. Several codes may be mapped to one character; the last one
    /// counts.
    reverse_map: BTreeMap<u32, u32>,
    base_map: Option<Cid2UnicodeMap>,
}

impl ToUnicodeMap {
    /// `CPDF_ToUnicodeMap(RetainPtr<const CPDF_Stream> pStream)`
    pub fn new(stream: Rc<Stream>) -> Self {
        // `CPDF_ToUnicodeMap::Load`
        let mut acc = StreamAcc::new(stream);
        acc.load_all_data_filtered();
        Self::from_data(acc.get_span())
    }

    /// `CPDF_ToUnicodeMap::Load`, from the decoded data of the stream.
    pub fn from_data(data: &[u8]) -> Self {
        let mut map = ToUnicodeMap::default();
        let mut cid_set = CidSet::Unknown;
        let mut parser = SimpleParser::new(data);
        let mut previous_word: &[u8] = &[];
        loop {
            let mut word = parser.get_word();
            match word {
                b"" => break,
                b"beginbfchar" => word = map.handle_begin_bf_char(&mut parser, previous_word),
                b"beginbfrange" => word = map.handle_begin_bf_range(&mut parser, previous_word),
                b"/Adobe-Korea1-UCS2" => cid_set = CidSet::Korea1,
                b"/Adobe-Japan1-UCS2" => cid_set = CidSet::Japan1,
                b"/Adobe-CNS1-UCS2" => cid_set = CidSet::Cns1,
                b"/Adobe-GB1-UCS2" => cid_set = CidSet::Gb1,
                _ => {}
            }
            previous_word = word;
        }
        if cid_set != CidSet::Unknown {
            map.base_map = Some(FontGlobals::get_instance().get_cid2unicode_map(cid_set));
        }
        map
    }

    /// `CPDF_ToUnicodeMap::Lookup`: the text of a character code, empty if
    /// the map does not have the code.
    ///
    /// If the stream names one of Adobe's CID to Unicode maps, a code that
    /// has no entry is looked up there as a CID. Then the text is never
    /// empty: for a CID without a Unicode value it is the character U+0000,
    /// as in PDFium.
    ///
    /// Differs from PDFium: a surrogate pair is one character, and a single
    /// surrogate becomes U+FFFD. [`lookup_wide`](Self::lookup_wide) gives
    /// what PDFium gives.
    pub fn lookup(&self, charcode: u32) -> String {
        to_string(&self.lookup_wide(charcode))
    }

    /// `CPDF_ToUnicodeMap::Lookup`, with the `wchar_t`s that the
    /// `WideString` has in PDFium on Linux and macOS. They are UTF-16 code
    /// units as they are in the file, so a character above U+FFFF counts as
    /// two; only a range that runs over U+FFFF gives code points beyond it.
    pub fn lookup_wide(&self, charcode: u32) -> Vec<u32> {
        match (self.map.get(&charcode), &self.base_map) {
            (Some(Target::Single(value)), _) => vec![*value],
            (Some(Target::Multi { front, last }), _) => {
                let mut value = Vec::with_capacity(front.len() + 1);
                value.extend_from_slice(front);
                value.push(*last);
                value
            }
            // The code is truncated to 16 bits.
            (None, Some(base_map)) => vec![base_map.unicode_from_cid(charcode as u16)],
            (None, None) => Vec::new(),
        }
    }

    /// `CPDF_ToUnicodeMap::ReverseLookup`: the character code of a
    /// character. Codes that are mapped to several characters, and those of
    /// the base map, are not found.
    pub fn reverse_lookup(&self, unicode: u32) -> Option<u32> {
        self.reverse_map.get(&unicode).copied()
    }

    /// `CPDF_ToUnicodeMap::GetUnicodeCountByCharcodeForTesting`
    pub fn get_unicode_count_by_charcode_for_testing(&self, charcode: u32) -> usize {
        self.reverse_map
            .values()
            .filter(|&&code| code == charcode)
            .count()
    }

    /// The character codes that the stream has a mapping for, in order.
    pub fn charcodes(&self) -> impl Iterator<Item = u32> + '_ {
        self.map.keys().copied()
    }

    /// `CPDF_ToUnicodeMap::StringToCode`: the number in a hexadecimal string
    /// with its angle brackets.
    fn string_to_code(str: &[u8]) -> Option<u32> {
        let digits = Self::hex_string_content(str)?;
        let mut code: u32 = 0;
        for &c in digits {
            // Ignore whitespace https://crbug.com/42271078
            if pdf_char_is_whitespace(c) {
                continue;
            }
            if !fxsys_is_hex_digit(c) {
                return None;
            }
            code = code
                .checked_mul(16)?
                .checked_add(fxsys_hex_char_to_int(c) as u32)?;
        }
        Some(code)
    }

    /// `CPDF_ToUnicodeMap::StringToWideString`: the characters in a
    /// hexadecimal string, four digits to a character. What is left over at
    /// the end is dropped.
    fn string_to_wide_string(str: &[u8]) -> Vec<u32> {
        let mut result = Vec::new();
        let mut byte_pos = 0;
        let mut ch: u32 = 0;
        for &c in Self::hex_string_content(str).unwrap_or(&[]) {
            // Ignore whitespace https://crbug.com/42270019
            if pdf_char_is_whitespace(c) {
                continue;
            }
            if !fxsys_is_hex_digit(c) {
                break;
            }

            ch = ch * 16 + fxsys_hex_char_to_int(c) as u32;
            byte_pos += 1;
            if byte_pos == 4 {
                result.push(ch);
                byte_pos = 0;
                ch = 0;
            }
        }
        result
    }

    /// What is between the angle brackets, if there are some and something
    /// is between them.
    fn hex_string_content(str: &[u8]) -> Option<&[u8]> {
        let content = str.strip_prefix(b"<")?.strip_suffix(b">")?;
        (!content.is_empty()).then_some(content)
    }

    /// `CPDF_ToUnicodeMap::HandleBeginBFChar`. `previous_word` is the most
    /// recent word that `parser` returned. Returns the last word `parser`
    /// encountered.
    ///
    /// A section counts only as a whole: if an entry is broken, or the number
    /// of entries is not the one that is given before it, all of it is
    /// skipped.
    fn handle_begin_bf_char<'a>(
        &mut self,
        parser: &mut SimpleParser<'a>,
        previous_word: &[u8],
    ) -> &'a [u8] {
        let expected_count = expected_count(previous_word);
        let mut is_valid = expected_count.is_some();
        let expected_count = expected_count.unwrap_or(0);
        let mut code_words: Vec<(u32, &[u8])> = Vec::new();

        let last_word = loop {
            let word = parser.get_word();
            if word.is_empty() || word == b"endbfchar" {
                break word;
            }
            if !is_valid {
                continue; // Keep consuming words. Do nothing else.
            }

            let Some(code) = Self::string_to_code(word).filter(|&code| code <= CID_LIMIT) else {
                is_valid = false;
                continue;
            };

            code_words.push((code, parser.get_word()));

            if code_words.len() > expected_count {
                is_valid = false;
            }
        };

        if is_valid && code_words.len() == expected_count {
            for (code, word) in code_words {
                self.set_code(code, Self::string_to_wide_string(word));
            }
        }
        last_word
    }

    /// `CPDF_ToUnicodeMap::HandleBeginBFRange`. As
    /// [`handle_begin_bf_char`](Self::handle_begin_bf_char).
    fn handle_begin_bf_range<'a>(
        &mut self,
        parser: &mut SimpleParser<'a>,
        previous_word: &[u8],
    ) -> &'a [u8] {
        let expected_count = expected_count(previous_word);
        let mut is_valid = expected_count.is_some();
        let expected_count = expected_count.unwrap_or(0);
        let mut ranges: Vec<Range<'a>> = Vec::new();

        let last_word = loop {
            let word = parser.get_word();
            if word.is_empty() || word == b"endbfrange" {
                break word;
            }
            if !is_valid {
                continue; // Keep consuming words. Do nothing else.
            }

            let Some(low_code) = Self::string_to_code(word) else {
                is_valid = false;
                continue;
            };

            let Some(high_code) = Self::string_to_code(parser.get_word()) else {
                is_valid = false;
                continue;
            };

            // Only the last byte of a code can run through a range.
            let high_code = (low_code & 0xffffff00) | (high_code & 0xff);
            if low_code > CID_LIMIT || high_code > CID_LIMIT || low_code > high_code {
                is_valid = false;
                continue;
            }

            let start = parser.get_word();
            if start == b"[" {
                let code_words = (low_code..=high_code).map(|_| parser.get_word()).collect();
                ranges.push(Range::CodeWord {
                    low_code,
                    code_words,
                });

                if ranges.len() > expected_count {
                    is_valid = false;
                    continue;
                }

                if parser.get_word() != b"]" {
                    is_valid = false;
                }
                continue;
            }

            let destcode = Self::string_to_wide_string(start);
            match destcode[..] {
                [] => {
                    is_valid = false;
                    continue;
                }
                [start_value] => ranges.push(Range::SingleDest {
                    low_code,
                    high_code,
                    start_value,
                }),
                _ => ranges.push(Range::MultiDest {
                    low_code,
                    high_code,
                    destcode,
                }),
            }

            if ranges.len() > expected_count {
                is_valid = false;
            }
        };

        if is_valid && ranges.len() == expected_count {
            for range in ranges {
                match range {
                    Range::CodeWord {
                        low_code,
                        code_words,
                    } => {
                        for (code, code_word) in (low_code..).zip(code_words) {
                            self.set_code(code, Self::string_to_wide_string(code_word));
                        }
                    }
                    Range::SingleDest {
                        low_code,
                        high_code,
                        start_value,
                    } => {
                        for (code, value) in (low_code..=high_code).zip(start_value..) {
                            self.insert_into_maps(code, Target::Single(value));
                        }
                    }
                    Range::MultiDest {
                        low_code,
                        high_code,
                        destcode,
                    } => {
                        // `StringDataAdd` counts up the last character. The
                        // carry to the one before it, which it provides for,
                        // does not occur: no character here is near the
                        // largest `wchar_t`.
                        if let Some((&start, front)) = destcode.split_last() {
                            let front: Rc<[u32]> = front.into();
                            for (code, last) in (low_code..=high_code).zip(start..) {
                                let front = Rc::clone(&front);
                                self.insert_into_maps(code, Target::Multi { front, last });
                            }
                        }
                    }
                }
            }
        }
        last_word
    }

    /// `CPDF_ToUnicodeMap::SetCode`
    fn set_code(&mut self, srccode: u32, destcode: Vec<u32>) {
        match destcode[..] {
            [] => {}
            [single] => self.insert_into_maps(srccode, Target::Single(single)),
            [ref front @ .., last] => {
                let front = front.into();
                self.insert_into_maps(srccode, Target::Multi { front, last });
            }
        }
    }

    /// `CPDF_ToUnicodeMap::InsertIntoMaps`: inserts into `map`, and into
    /// `reverse_map` for single characters.
    ///
    /// Adobe TN #5014, "Adobe CMap and CIDFont Files Specification": "Code
    /// mappings (unlike codespace ranges) may overlap, but succeeding maps
    /// superceded preceding maps." A later bfchar or bfrange entry therefore
    /// replaces an earlier mapping for the same code, which subset fonts rely
    /// on when a catch-all bfrange is followed by overrides for individual
    /// codes.
    ///
    /// As in PDFium (crbug.com/554790604), what the replaced mapping put into
    /// `reverse_map` stays there.
    fn insert_into_maps(&mut self, code: u32, destcode: Target) {
        if let Target::Single(unicode) = destcode {
            self.reverse_map.insert(unicode, code);
        }
        self.map.insert(code, destcode);
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/font/cpdf_tounicodemap_unittest.cpp

    use super::*;

    fn map_of(input: impl AsRef<[u8]>) -> ToUnicodeMap {
        ToUnicodeMap::new(Stream::from_span(input.as_ref()))
    }

    /// `StringToWideString`, with the characters as a string.
    fn wide(str: &[u8]) -> String {
        to_string(&ToUnicodeMap::string_to_wide_string(str))
    }

    #[test]
    fn to_unicode_map_test_string_to_code() {
        for (str, code) in [
            (&b"<0001>"[..], 1),
            (b"<c2>", 194),
            (b"<A2>", 162),
            (b"<Af2>", 2802),
            (b"<FFFFFFFF>", 4294967295),
            // Whitespaces within the string are ignored.
            (b"<00\n0\r1>", 1),
            (b"<c 2>", 194),
            (b"<A2\r\n>", 162),
        ] {
            assert_eq!(ToUnicodeMap::string_to_code(str), Some(code));
        }

        for str in [
            // Integer overflow
            &b"<100000000>"[..],
            b"<1abcdFFFF>",
            // Invalid string
            b"",
            b"<>",
            b"12",
            b"<12",
            b"12>",
            b"<1-7>",
            b"00AB",
            b"<00NN>",
        ] {
            assert_eq!(ToUnicodeMap::string_to_code(str), None);
        }
    }

    #[test]
    fn to_unicode_map_test_string_to_wide_string() {
        for str in [&b""[..], b"1234", b"<c2", b"<c2D2", b"c2ab>"] {
            assert_eq!("", wide(str));
        }

        assert_eq!("\u{c2ab}", wide(b"<c2ab>"));
        assert_eq!("\u{c2ab}", wide(b"<c2abab>"));

        for str in [
            &b"<c2abFaAb>"[..],
            b"<c2abFaAb12>",
            b"<c2ab FaAb>",
            b"<c2ab FaAb12>",
            b"<c2ab FaAb 12>",
            b"< c 2 a b  F a A b  1 2 >",
        ] {
            assert_eq!("\u{c2ab}\u{faab}", wide(str));
        }
    }

    #[test]
    fn to_unicode_map_test_handle_begin_bf_char_rejects_invalid_cid_values() {
        for input in [
            "1 beginbfchar<00NN><0041>endbfchar",
            "1 beginbfchar<100000000><0041>endbfchar",
        ] {
            let map = map_of(input);
            assert_eq!("", map.lookup(0));
            assert_eq!(None, map.reverse_lookup(0x0041));
            assert_eq!(0, map.get_unicode_count_by_charcode_for_testing(0));
        }
    }

    #[test]
    fn to_unicode_map_test_handle_begin_bf_char_bad_count() {
        for input in [
            "1 beginbfchar<1><0041><2><0042>endbfchar",
            "3 beginbfchar<1><0041><2><0042>endbfchar",
        ] {
            let map = map_of(input);
            assert_eq!(None, map.reverse_lookup(0x0041));
            assert_eq!(None, map.reverse_lookup(0x0042));
            assert_eq!(0, map.get_unicode_count_by_charcode_for_testing(1));
            assert_eq!(0, map.get_unicode_count_by_charcode_for_testing(2));
        }
    }

    #[test]
    fn to_unicode_map_test_handle_begin_bf_char_tolerate_out_of_spec_count() {
        // Tolerate more than 100 entries: the 112 codes from 0 on, each
        // mapped to itself with bit 3 inverted, as the original spells out.
        let mut input = String::from("112 beginbfchar");
        for code in 0..112 {
            input += &format!("<{code:04X}><{:04X}>", code ^ 8);
        }
        input += "endbfchar";
        let map = map_of(input);
        assert_eq!(Some(9), map.reverse_lookup(0x0001));
        assert_eq!(Some(111), map.reverse_lookup(0x0067));
        assert_eq!(1, map.get_unicode_count_by_charcode_for_testing(1));
        assert_eq!(1, map.get_unicode_count_by_charcode_for_testing(111));
    }

    #[test]
    fn to_unicode_map_test_handle_begin_bf_range_rejects_invalid_cid_values() {
        for (input, charcodes) in [
            (
                "1 beginbfrange<FFFFFFFF><FFFFFFFF>[<0041>]endbfrange",
                &[0xffffffff][..],
            ),
            (
                "1 beginbfrange<FFFFFFFF><FFFFFFFF><0042>endbfrange",
                &[0xffffffff],
            ),
            (
                "1 beginbfrange<FFFFFFFF><FFFFFFFF><00410042>endbfrange",
                &[0xffffffff],
            ),
            (
                "1 beginbfrange<0001><10000>[<0041>]endbfrange",
                &[0xffffffff, 0x0001, 0xffff, 0x10000],
            ),
            (
                "1 beginbfrange<10000><10001>[<0041>]endbfrange",
                &[0x10000, 0x10001],
            ),
            (
                "1 beginbfrange<0006><0004>[<0041>]endbfrange",
                &[0x0004, 0x0005, 0x0006],
            ),
        ] {
            let map = map_of(input);
            for &charcode in charcodes {
                assert_eq!("", map.lookup(charcode), "{input}");
            }
        }
    }

    #[test]
    fn to_unicode_map_test_handle_begin_bf_range_rejects_mismatched_bracket() {
        let map = map_of("1 beginbfrange<3><3>[<0041>}endbfrange");
        assert_eq!(None, map.reverse_lookup(0x0041));
        assert_eq!(0, map.get_unicode_count_by_charcode_for_testing(3));
    }

    #[test]
    fn to_unicode_map_test_handle_begin_bf_range_rejects_empty_dest() {
        for input in [
            "1 beginbfrange<1><2><>endbfrange",
            "1 beginbfrange<1><2><00>endbfrange",
            "1 beginbfrange<1><2>foo endbfrange",
            "1 beginbfrange<1><2>endbfrange",
            "1 beginbfrange<1><2>foo<3><4><0041>endbfrange",
            "2 beginbfrange<1><2><><3><4><0041>endbfrange",
            "2 beginbfrange<1><2><0041><3><4><>endbfrange",
            "1 beginbfrange<1><2>endbfrange<3><4><0041>endbfrange",
        ] {
            let map = map_of(input);
            for charcode in 1..=4 {
                assert_eq!("", map.lookup(charcode), "{input}");
                assert_eq!(
                    0,
                    map.get_unicode_count_by_charcode_for_testing(charcode),
                    "{input}"
                );
            }
            assert_eq!(None, map.reverse_lookup(0x0001), "{input}");
            assert_eq!(None, map.reverse_lookup(0x0041), "{input}");
            assert_eq!(None, map.reverse_lookup(0x0042), "{input}");
        }

        let map = map_of(
            "1 beginbfrange<1><2>foo endbfrange\n\
             1 beginbfrange<5><6><0050>endbfrange",
        );
        assert_eq!("", map.lookup(1));
        assert_eq!("", map.lookup(2));
        assert_eq!(0, map.get_unicode_count_by_charcode_for_testing(1));
        assert_eq!(0, map.get_unicode_count_by_charcode_for_testing(2));
        assert_eq!("P", map.lookup(5));
        assert_eq!("Q", map.lookup(6));
    }

    #[test]
    fn to_unicode_map_test_handle_begin_bf_range_bad_count() {
        for input in [
            "1 beginbfrange<1><2><0040><4><5><0050>endbfrange",
            "3 beginbfrange<1><2><0040><4><5><0050>endbfrange",
        ] {
            let map = map_of(input);
            for unicode in 0x0039..0x0053 {
                assert_eq!(None, map.reverse_lookup(unicode));
            }
            for charcode in 0..7 {
                assert_eq!(0, map.get_unicode_count_by_charcode_for_testing(charcode));
            }
        }
    }

    #[test]
    fn to_unicode_map_test_handle_begin_bf_range_good_count() {
        let map = map_of("2 beginbfrange<1><2><0040><4><5><0050>endbfrange");
        for (unicode, charcode) in [
            (0x0039, None),
            (0x0040, Some(1)),
            (0x0041, Some(2)),
            (0x0042, None),
            (0x0049, None),
            (0x0050, Some(4)),
            (0x0051, Some(5)),
            (0x0052, None),
        ] {
            assert_eq!(charcode, map.reverse_lookup(unicode));
        }
        for (charcode, count) in [0, 1, 1, 0, 1, 1, 0].into_iter().enumerate() {
            assert_eq!(
                count,
                map.get_unicode_count_by_charcode_for_testing(charcode as u32)
            );
        }
    }

    #[test]
    fn to_unicode_map_test_handle_begin_bf_range_dest_large_value() {
        let map = map_of("1 beginbfrange<0010><00ff><fff0>endbfrange");
        assert_eq!("\u{fff0}", map.lookup(0x10));
        assert_eq!("\u{fff1}", map.lookup(0x11));
        assert_eq!("\u{ffff}", map.lookup(0x1f));
        assert_eq!("\u{10000}", map.lookup(0x20));
        assert_eq!(Some(16), map.reverse_lookup(0xfff0));
        assert_eq!(Some(17), map.reverse_lookup(0xfff1));
        assert_eq!(Some(31), map.reverse_lookup(0xffff));
        assert_eq!(Some(32), map.reverse_lookup(0x10000));
    }

    #[test]
    fn to_unicode_map_test_insert_into_maps() {
        // Both the CIDs and the unicodes are different.
        let map = map_of("2 beginbfchar<1><0041><2><0042>endbfchar");
        assert_eq!(Some(1), map.reverse_lookup(0x0041));
        assert_eq!(Some(2), map.reverse_lookup(0x0042));
        assert_eq!(1, map.get_unicode_count_by_charcode_for_testing(1));
        assert_eq!(1, map.get_unicode_count_by_charcode_for_testing(2));

        // The same CID with different unicodes.
        let map = map_of("2 beginbfrange<0><0><0041><0><0><0042>endbfrange");
        assert_eq!(Some(0), map.reverse_lookup(0x0041));
        assert_eq!(Some(0), map.reverse_lookup(0x0042));
        assert_eq!(2, map.get_unicode_count_by_charcode_for_testing(0));

        // Duplicate mappings of CID 0 to unicode "A". There should be only 1
        // entry in `reverse_map`.
        let map = map_of(
            "1 beginbfrange<0><0>[<0041>]endbfrange\n\
             1 beginbfchar<0><0041>endbfchar",
        );
        assert_eq!(Some(0), map.reverse_lookup(0x0041));
        assert_eq!(1, map.get_unicode_count_by_charcode_for_testing(0));
    }

    #[test]
    fn to_unicode_map_test_succeeding_maps_supersede_preceding() {
        // bfchar entries override an earlier catch-all bfrange, including
        // when the unicode is numerically above the charcode.
        let map = map_of(
            "1 beginbfrange<00><FF><0000>endbfrange\n\
             3 beginbfchar<41><00F3><42><00BA><43><20AC>endbfchar",
        );
        assert_eq!("\u{00f3}", map.lookup(0x41));
        assert_eq!("\u{00ba}", map.lookup(0x42));
        assert_eq!("\u{20ac}", map.lookup(0x43));
        // A charcode no later entry mentions keeps the range's mapping.
        assert_eq!("D", map.lookup(0x44));

        // A later bfrange overrides an earlier one the same way.
        let map = map_of(
            "1 beginbfrange<00><FF><0000>endbfrange\n\
             1 beginbfrange<70><71><00E9>endbfrange",
        );
        assert_eq!("\u{00e9}", map.lookup(0x70));
        assert_eq!("\u{00ea}", map.lookup(0x71));
        assert_eq!("r", map.lookup(0x72));

        // A mapping to a lower unicode also wins when it comes later.
        let map = map_of(
            "1 beginbfchar<41><00F3>endbfchar\n\
             1 beginbfchar<41><0041>endbfchar",
        );
        assert_eq!("A", map.lookup(0x41));
    }

    #[test]
    fn to_unicode_map_test_non_bmp_unicode_lookup() {
        let map = map_of("1 beginbfchar<01><d841de76>endbfchar");
        assert_eq!([0xd841, 0xde76], map.lookup_wide(0x01)[..]);
        assert_eq!("\u{20676}", map.lookup(0x01));
        // TODO(crbug.com/374947848): Should return 1.
        assert_eq!(None, map.reverse_lookup(0x20676));
    }

    #[test]
    fn to_unicode_map_test_multi_char_reverse_lookup() {
        let map = map_of(
            "1 beginbfchar<01><00410042>endbfchar\n\
             1 beginbfrange<02><02>[<00430044>]endbfrange",
        );
        assert_eq!("AB", map.lookup(0x01));
        assert_eq!("CD", map.lookup(0x02));
        assert_eq!(None, map.reverse_lookup(0x80000000));
        assert_eq!(None, map.reverse_lookup(0x80000001));
        assert_eq!(0, map.get_unicode_count_by_charcode_for_testing(0x01));
        assert_eq!(0, map.get_unicode_count_by_charcode_for_testing(0x02));
    }

    // Not from PDFium.

    #[test]
    fn multi_char_range_counts_up_the_last_character() {
        let map = map_of("1 beginbfrange<10><12><0041fffe>endbfrange");
        assert_eq!([0x41, 0xfffe], map.lookup_wide(0x10)[..]);
        assert_eq!([0x41, 0xffff], map.lookup_wide(0x11)[..]);
        assert_eq!([0x41, 0x10000], map.lookup_wide(0x12)[..]);
        assert_eq!("A\u{10000}", map.lookup(0x12));
        assert_eq!([0x10, 0x11, 0x12], map.charcodes().collect::<Vec<_>>()[..]);
    }

    #[test]
    fn single_surrogates() {
        let map = map_of("2 beginbfchar<01><d841><02><de760041d841>endbfchar");
        assert_eq!("\u{fffd}", map.lookup(1));
        assert_eq!([0xd841], map.lookup_wide(1)[..]);
        assert_eq!(Some(1), map.reverse_lookup(0xd841));
        assert_eq!("\u{fffd}A\u{fffd}", map.lookup(2));
    }

    #[test]
    fn base_map() {
        let map = map_of("/Adobe-Japan1-UCS2 usecmap 1 beginbfchar<22><0061>endbfchar");
        assert_eq!("a", map.lookup(34));
        assert_eq!("B", map.lookup(35));
        assert_eq!("\u{3042}", map.lookup(843));
        // Truncated to 16 bits.
        assert_eq!("\u{3042}", map.lookup(0x10000 + 843));
        assert_eq!("\u{fffd}", map.lookup(0));
        assert_eq!("\0", map.lookup(0xffff));
        // The base map is not searched the other way round.
        assert_eq!(None, map.reverse_lookup('B' as u32));
        assert_eq!(Some(34), map.reverse_lookup('a' as u32));
    }

    #[test]
    fn counts_out_of_range() {
        for count in ["-1", "160001", "99999999999", "2"] {
            let map = map_of(format!("{count} beginbfchar<1><0041>endbfchar"));
            assert_eq!("", map.lookup(1), "{count}");
        }
        // A word that is no number is a count of 0.
        let map = map_of("beginbfchar endbfchar 1 beginbfchar<1><0041>endbfchar");
        assert_eq!("A", map.lookup(1));
    }
}
