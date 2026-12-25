// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_cmapparser.cpp,
// cpdf_cmapparser.h

//! The CMap language, as far as PDFium reads it: code space ranges, `cidchar`
//! and `cidrange`, the writing mode and the ordering. `usecmap` is ignored.

use fxcrt::extension::{
    fxsys_decimal_char_to_int, fxsys_hex_char_to_int, fxsys_is_decimal_digit, fxsys_is_hex_digit,
};

use crate::cid_set::CidSet;
use crate::cmap::{CMap, CidRange, CodeRange, CodingScheme};

/// `CMap_GetString`: the word without its first two bytes. Written for a
/// time when words were kept in another way: from the string `(Japan1)` it
/// makes `apan1)`, so that the ordering of an embedded CMap is never one
/// that PDFium knows.
fn cmap_get_string(word: &[u8]) -> &[u8] {
    word.get(2..).unwrap_or(&[])
}

/// `CPDF_CMapParser::Status`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Start,
    ProcessingCidChar,
    ProcessingCidRange,
    ProcessingRegistry,
    ProcessingOrdering,
    ProcessingSupplement,
    ProcessingWMode,
    ProcessingCodeSpaceRange,
}

/// `CPDF_CMapParser`: is given the words of a CMap one after the other and
/// fills in a [`CMap`].
#[derive(Debug)]
pub struct CMapParser<'c, 'w> {
    status: Status,
    /// `code_seq_`: how many codes of the current entry, or of the current
    /// code space block, were read.
    code_seq: usize,
    cmap: &'c mut CMap,
    ranges: Vec<CodeRange>,
    pending_ranges: Vec<CodeRange>,
    additional_charcode_to_cid_mappings: Vec<CidRange>,
    last_word: &'w [u8],
    code_points: [u32; 4],
}

impl<'c, 'w> CMapParser<'c, 'w> {
    /// `CPDF_CMapParser(CPDF_CMap* pCMap)`
    pub fn new(cmap: &'c mut CMap) -> Self {
        CMapParser {
            status: Status::Start,
            code_seq: 0,
            cmap,
            ranges: Vec::new(),
            pending_ranges: Vec::new(),
            additional_charcode_to_cid_mappings: Vec::new(),
            last_word: &[],
            code_points: [0; 4],
        }
    }

    /// `~CPDF_CMapParser`: hands the ranges over to the CMap. Without this
    /// call they are lost.
    pub fn finish(self) {
        self.cmap
            .set_additional_mappings(self.additional_charcode_to_cid_mappings);
        self.cmap.set_mixed_four_byte_leading_ranges(self.ranges);
    }

    /// `CPDF_CMapParser::ParseWord`
    pub fn parse_word(&mut self, word: &'w [u8]) {
        debug_assert!(!word.is_empty());

        match word {
            b"begincidchar" => {
                self.status = Status::ProcessingCidChar;
                self.code_seq = 0;
            }
            b"begincidrange" => {
                self.status = Status::ProcessingCidRange;
                self.code_seq = 0;
            }
            b"endcidrange" | b"endcidchar" => self.status = Status::Start,
            b"/WMode" => self.status = Status::ProcessingWMode,
            b"/Registry" => self.status = Status::ProcessingRegistry,
            b"/Ordering" => self.status = Status::ProcessingOrdering,
            b"/Supplement" => self.status = Status::ProcessingSupplement,
            b"begincodespacerange" => {
                self.status = Status::ProcessingCodeSpaceRange;
                self.code_seq = 0;
            }
            b"usecmap" => {}
            _ => match self.status {
                Status::Start => {}
                Status::ProcessingCidChar => self.handle_cid(word, true),
                Status::ProcessingCidRange => self.handle_cid(word, false),
                Status::ProcessingRegistry | Status::ProcessingSupplement => {
                    self.status = Status::Start;
                }
                Status::ProcessingOrdering => {
                    self.cmap
                        .set_charset(Self::charset_from_ordering(cmap_get_string(word)));
                    self.status = Status::Start;
                }
                Status::ProcessingWMode => {
                    self.cmap.set_vertical(Self::get_code(word) != 0);
                    self.status = Status::Start;
                }
                Status::ProcessingCodeSpaceRange => self.handle_code_space_range(word),
            },
        }
        self.last_word = word;
    }

    /// `CPDF_CMapParser::HandleCid`
    fn handle_cid(&mut self, word: &[u8], is_char: bool) {
        let required_code_points = if is_char { 2 } else { 3 };
        // `code_seq` is below `required_code_points`: it is reset when the
        // block begins and after each entry.
        if let Some(code_point) = self.code_points.get_mut(self.code_seq) {
            *code_point = Self::get_code(word);
        }
        self.code_seq += 1;
        if self.code_seq < required_code_points {
            return;
        }

        let start_code = self.code_points[0];
        // The CID is truncated to 16 bits.
        let (end_code, start_cid) = if is_char {
            (start_code, self.code_points[1] as u16)
        } else {
            (self.code_points[1], self.code_points[2] as u16)
        };
        if (end_code as usize) < CMap::DIRECT_MAP_TABLE_SIZE {
            self.cmap
                .set_direct_charcode_to_cid_table_range(start_code, end_code, start_cid);
        } else {
            self.additional_charcode_to_cid_mappings.push(CidRange {
                start_code,
                end_code,
                start_cid,
            });
        }
        self.code_seq = 0;
    }

    /// `CPDF_CMapParser::HandleCodeSpaceRange`
    fn handle_code_space_range(&mut self, word: &[u8]) {
        if word != b"endcodespacerange" {
            if word.first() != Some(&b'<') {
                return;
            }

            if self.code_seq % 2 == 1
                && let Some(range) = Self::get_code_range(self.last_word, word)
            {
                self.pending_ranges.push(range);
            }
            self.code_seq += 1;
            return;
        }

        let segs = self.ranges.len() + self.pending_ranges.len();
        if segs == 1 {
            let first_range = self.ranges.first().or(self.pending_ranges.first());
            let two_bytes = first_range.is_some_and(|range| range.char_size == 2);
            self.cmap.set_coding_scheme(if two_bytes {
                CodingScheme::TwoBytes
            } else {
                CodingScheme::OneByte
            });
        } else if segs > 1 {
            self.cmap.set_coding_scheme(CodingScheme::MixedFourBytes);
            self.ranges.append(&mut self.pending_ranges);
        }
        self.status = Status::Start;
    }

    /// `CPDF_CMapParser::GetCode`: the number that a word begins with, in
    /// hexadecimal after a `<`, else decimal. Zero if it has more than 32
    /// bits.
    fn get_code(word: &[u8]) -> u32 {
        let number = if let Some(digits) = word.strip_prefix(b"<") {
            digits
                .iter()
                .take_while(|&&c| fxsys_is_hex_digit(c))
                .try_fold(0u32, |num, &c| {
                    num.checked_mul(16)?
                        .checked_add(fxsys_hex_char_to_int(c) as u32)
                })
        } else {
            word.iter()
                .take_while(|&&c| fxsys_is_decimal_digit(c))
                .try_fold(0u32, |num, &c| {
                    num.checked_mul(10)?
                        .checked_add(fxsys_decimal_char_to_int(c) as u32)
                })
        };
        number.unwrap_or(0)
    }

    /// `CPDF_CMapParser::GetCodeRange`: the code space range from `first` to
    /// `second`, two strings in angle brackets. The first one says how many
    /// bytes the codes have.
    fn get_code_range(first: &[u8], second: &[u8]) -> Option<CodeRange> {
        if first.first() != Some(&b'<') {
            return None;
        }

        let digits = &first[1..];
        let char_size = digits
            .iter()
            .position(|&c| c == b'>')
            .unwrap_or(digits.len())
            / 2;
        if char_size > 4 {
            return None;
        }

        // Digits that are none count as zero, and so do missing ones.
        let byte = |word: &[u8], i: usize| {
            let digit = |at: usize| fxsys_hex_char_to_int(word.get(at).copied().unwrap_or(b'0'));
            (digit(i * 2 + 1) * 16 + digit(i * 2 + 2)) as u8
        };
        let mut range = CodeRange {
            char_size,
            ..CodeRange::default()
        };
        for i in 0..char_size {
            range.lower[i] = byte(first, i);
            range.upper[i] = byte(second, i);
        }
        Some(range)
    }

    /// `CPDF_CMapParser::CharsetFromOrdering`: the character collection with
    /// the given `/Ordering`.
    pub fn charset_from_ordering(ordering: &[u8]) -> CidSet {
        match ordering {
            b"GB1" => CidSet::Gb1,
            b"CNS1" => CidSet::Cns1,
            b"Japan1" => CidSet::Japan1,
            b"Korea1" => CidSet::Korea1,
            b"UCS" => CidSet::Unicode,
            _ => CidSet::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/font/cpdf_cmapparser_unittest.cpp

    use super::*;

    #[test]
    fn cmap_parser_test_get_code() {
        assert_eq!(0, CMapParser::get_code(b""));
        assert_eq!(0, CMapParser::get_code(b"<"));
        assert_eq!(194, CMapParser::get_code(b"<c2"));
        assert_eq!(162, CMapParser::get_code(b"<A2"));
        assert_eq!(2802, CMapParser::get_code(b"<Af2"));
        assert_eq!(162, CMapParser::get_code(b"<A2z"));

        assert_eq!(12, CMapParser::get_code(b"12"));
        assert_eq!(12, CMapParser::get_code(b"12d"));
        assert_eq!(128, CMapParser::get_code(b"128"));

        assert_eq!(4294967295, CMapParser::get_code(b"<FFFFFFFF"));

        // Overflow a uint32_t.
        assert_eq!(0, CMapParser::get_code(b"<100000000"));
    }

    #[test]
    fn cmap_parser_test_get_code_range() {
        // Must start with a <
        assert_eq!(CMapParser::get_code_range(b"", b""), None);
        assert_eq!(CMapParser::get_code_range(b"A", b""), None);

        // char_size must be <= 4
        assert_eq!(CMapParser::get_code_range(b"<aaaaaaaaaa>", b""), None);

        let range = CMapParser::get_code_range(b"<12345678>", b"<87654321>").unwrap();
        assert_eq!(4, range.char_size);
        assert_eq!([18, 52, 86, 120], range.lower);
        assert_eq!([135, 101, 67, 33], range.upper);

        // Hex characters
        let range = CMapParser::get_code_range(b"<a1>", b"<F3>").unwrap();
        assert_eq!(1, range.char_size);
        assert_eq!(161, range.lower[0]);
        assert_eq!(243, range.upper[0]);

        // The second string should return 0's if it is shorter
        let range = CMapParser::get_code_range(b"<a1>", b"").unwrap();
        assert_eq!(1, range.char_size);
        assert_eq!(161, range.lower[0]);
        assert_eq!(0, range.upper[0]);
    }

    // Not from PDFium.

    #[test]
    fn code_range_without_an_end() {
        let range = CMapParser::get_code_range(b"<", b"<ff>").unwrap();
        assert_eq!(0, range.char_size);
        let range = CMapParser::get_code_range(b"<123", b"<ff").unwrap();
        assert_eq!(1, range.char_size);
        assert_eq!((0x12, 0xff), (range.lower[0], range.upper[0]));
    }

    #[test]
    fn charset_from_ordering() {
        for (ordering, expected) in [
            (&b"GB1"[..], CidSet::Gb1),
            (b"CNS1", CidSet::Cns1),
            (b"Japan1", CidSet::Japan1),
            (b"Korea1", CidSet::Korea1),
            (b"UCS", CidSet::Unicode),
            (b"Identity", CidSet::Unknown),
            (b"", CidSet::Unknown),
        ] {
            assert_eq!(CMapParser::charset_from_ordering(ordering), expected);
        }
    }

    #[test]
    fn ordering_of_an_embedded_cmap_is_not_recognized() {
        let cmap = CMap::from_embedded_data(b"/Ordering (Japan1) def");
        assert_eq!(cmap.get_charset(), CidSet::Unknown);
        // What it would take.
        let cmap = CMap::from_embedded_data(b"/Ordering --Japan1 def");
        assert_eq!(cmap.get_charset(), CidSet::Japan1);
    }

    #[test]
    fn a_single_code_space_range_waits_for_a_second() {
        // One range gives one or two bytes and is not used otherwise.
        let one = b"1 begincodespacerange <00> <7f> endcodespacerange ";
        let cmap = CMap::from_embedded_data(one);
        assert_eq!(cmap.get_coding_scheme(), CodingScheme::OneByte);
        assert_eq!(cmap.get_next_char(b"\xff", &mut 0), 0xff);

        // A block of its own is as good as a second line of the block.
        let two = [
            &one[..],
            b"1 begincodespacerange <8000> <ffff> endcodespacerange",
        ]
        .concat();
        let cmap = CMap::from_embedded_data(&two);
        assert_eq!(cmap.get_coding_scheme(), CodingScheme::MixedFourBytes);
        assert_eq!(cmap.get_next_char(b"\x20", &mut 0), 0x20);
        assert_eq!(cmap.get_next_char(b"\x80\x20", &mut 0), 0x8020);
    }
}
