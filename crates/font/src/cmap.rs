// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_cmap.cpp, cpdf_cmap.h

//! CMaps: how the string of a composite font is split into character codes,
//! and which CID each code stands for.

use fxcrt::ByteString;
use fxcrt::bytestring::AsByteStringView;
use parser::SimpleParser;

use crate::cid_set::CidSet;
use crate::cmap_parser::CMapParser;
use crate::font_globals::FontGlobals;

/// `CIDCoding`: what the character codes of a CMap are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CidCoding {
    /// `kUNKNOWN`
    #[default]
    Unknown,
    /// `kGB`
    Gb,
    /// `kBIG5`
    Big5,
    /// `kJIS`
    Jis,
    /// `kKOREA`
    Korea,
    /// `kUCS2`
    Ucs2,
    /// `kCID`: the codes are the CIDs, as in Identity-H.
    Cid,
    /// `kUTF16`
    Utf16,
}

/// `CPDF_CMap::CodingScheme`: how many bytes a character code has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CodingScheme {
    OneByte,
    #[default]
    TwoBytes,
    /// One byte, or two if the first is one of the leading bytes.
    MixedTwoBytes,
    /// One to four bytes, by the code space ranges.
    MixedFourBytes,
}

/// `CPDF_CMap::CodeRange`: a code space range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CodeRange {
    /// `char_size_`: the number of bytes of the codes, at most 4.
    pub char_size: usize,
    /// `lower_`
    pub lower: [u8; 4],
    /// `upper_`
    pub upper: [u8; 4],
}

/// `CPDF_CMap::CIDRange`: consecutive character codes with consecutive CIDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CidRange {
    /// `start_code_`
    pub start_code: u32,
    /// `end_code_`
    pub end_code: u32,
    /// `start_cid_`
    pub start_cid: u16,
}

/// `ByteRange`: first and last byte, both inclusive.
type ByteRange = (u8, u8);

/// `PredefinedCMap`
struct PredefinedCMap {
    /// The name without `-H` or `-V`.
    name: &'static str,
    charset: CidSet,
    coding: CidCoding,
    coding_scheme: CodingScheme,
    leading_segs: &'static [ByteRange],
}

const fn predefined(
    name: &'static str,
    charset: CidSet,
    coding: CidCoding,
    coding_scheme: CodingScheme,
    leading_segs: &'static [ByteRange],
) -> PredefinedCMap {
    PredefinedCMap {
        name,
        charset,
        coding,
        coding_scheme,
        leading_segs,
    }
}

/// `kPredefinedCMaps`
#[rustfmt::skip]
static PREDEFINED_CMAPS: [PredefinedCMap; 32] = {
    use CidCoding::{Big5, Gb, Jis, Korea, Ucs2, Utf16};
    use CidSet::{Cns1, Gb1, Japan1, Korea1};
    use CodingScheme::{MixedTwoBytes, TwoBytes};
    [
        predefined("GB-EUC", Gb1, Gb, MixedTwoBytes, &[(0xa1, 0xfe)]),
        predefined("GBpc-EUC", Gb1, Gb, MixedTwoBytes, &[(0xa1, 0xfc)]),
        predefined("GBK-EUC", Gb1, Gb, MixedTwoBytes, &[(0x81, 0xfe)]),
        predefined("GBKp-EUC", Gb1, Gb, MixedTwoBytes, &[(0x81, 0xfe)]),
        predefined("GBK2K-EUC", Gb1, Gb, MixedTwoBytes, &[(0x81, 0xfe)]),
        predefined("GBK2K", Gb1, Gb, MixedTwoBytes, &[(0x81, 0xfe)]),
        predefined("UniGB-UCS2", Gb1, Ucs2, TwoBytes, &[]),
        predefined("UniGB-UTF16", Gb1, Utf16, TwoBytes, &[]),
        predefined("B5pc", Cns1, Big5, MixedTwoBytes, &[(0xa1, 0xfc)]),
        predefined("HKscs-B5", Cns1, Big5, MixedTwoBytes, &[(0x88, 0xfe)]),
        predefined("ETen-B5", Cns1, Big5, MixedTwoBytes, &[(0xa1, 0xfe)]),
        predefined("ETenms-B5", Cns1, Big5, MixedTwoBytes, &[(0xa1, 0xfe)]),
        predefined("UniCNS-UCS2", Cns1, Ucs2, TwoBytes, &[]),
        predefined("UniCNS-UTF16", Cns1, Utf16, TwoBytes, &[]),
        predefined("83pv-RKSJ", Japan1, Jis, MixedTwoBytes, &[(0x81, 0x9f), (0xe0, 0xfc)]),
        predefined("90ms-RKSJ", Japan1, Jis, MixedTwoBytes, &[(0x81, 0x9f), (0xe0, 0xfc)]),
        predefined("90msp-RKSJ", Japan1, Jis, MixedTwoBytes, &[(0x81, 0x9f), (0xe0, 0xfc)]),
        predefined("90pv-RKSJ", Japan1, Jis, MixedTwoBytes, &[(0x81, 0x9f), (0xe0, 0xfc)]),
        predefined("Add-RKSJ", Japan1, Jis, MixedTwoBytes, &[(0x81, 0x9f), (0xe0, 0xfc)]),
        predefined("EUC", Japan1, Jis, MixedTwoBytes, &[(0x8e, 0x8e), (0xa1, 0xfe)]),
        predefined("H", Japan1, Jis, TwoBytes, &[(0x21, 0x7e)]),
        predefined("V", Japan1, Jis, TwoBytes, &[(0x21, 0x7e)]),
        predefined("Ext-RKSJ", Japan1, Jis, MixedTwoBytes, &[(0x81, 0x9f), (0xe0, 0xfc)]),
        predefined("UniJIS-UCS2", Japan1, Ucs2, TwoBytes, &[]),
        predefined("UniJIS-UCS2-HW", Japan1, Ucs2, TwoBytes, &[]),
        predefined("UniJIS-UTF16", Japan1, Utf16, TwoBytes, &[]),
        predefined("KSC-EUC", Korea1, CidCoding::Korea, MixedTwoBytes, &[(0xa1, 0xfe)]),
        predefined("KSCms-UHC", Korea1, Korea, MixedTwoBytes, &[(0x81, 0xfe)]),
        predefined("KSCms-UHC-HW", Korea1, Korea, MixedTwoBytes, &[(0x81, 0xfe)]),
        predefined("KSCpc-EUC", Korea1, Korea, MixedTwoBytes, &[(0xa1, 0xfd)]),
        predefined("UniKS-UCS2", Korea1, Ucs2, TwoBytes, &[]),
        predefined("UniKS-UTF16", Korea1, Utf16, TwoBytes, &[]),
    ]
};

/// `GetPredefinedCMap`. The last two bytes of a name of more than two are
/// taken off, whatever they are.
fn get_predefined_cmap(cmapid: &[u8]) -> Option<&'static PredefinedCMap> {
    let cmapid = if cmapid.len() > 2 {
        &cmapid[..cmapid.len() - 2]
    } else {
        cmapid
    };
    PREDEFINED_CMAPS
        .iter()
        .find(|map| map.name.as_bytes() == cmapid)
}

/// `LoadLeadingSegments`: for each byte, whether a second one follows it.
fn load_leading_segments(map: &PredefinedCMap) -> [bool; 256] {
    let mut segments = [false; 256];
    for &(first, last) in map.leading_segs {
        segments[first as usize..=last as usize].fill(true);
    }
    segments
}

/// What `CheckFourByteCodeRange` finds out about the bytes read so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FourByteCheck {
    /// 0: they do not begin a character code.
    None,
    /// 1: another byte is needed.
    Partial,
    /// 2: they are a character code.
    Complete,
}

/// `CheckFourByteCodeRange`
fn check_four_byte_code_range(codes: &[u8], ranges: &[CodeRange]) -> FourByteCheck {
    for range in ranges.iter().rev() {
        if range.char_size < codes.len() {
            continue;
        }
        let matched = count_matching(codes, range);
        if matched == range.char_size {
            return FourByteCheck::Complete;
        }
        // One byte in its range is enough, even if a later one is not.
        if matched != 0 {
            return if codes.len() == range.char_size {
                FourByteCheck::Complete
            } else {
                FourByteCheck::Partial
            };
        }
    }
    FourByteCheck::None
}

/// How many of `codes`, from the first on, lie between the bytes of `range`.
fn count_matching(codes: &[u8], range: &CodeRange) -> usize {
    codes
        .iter()
        .zip(range.lower.iter().zip(&range.upper))
        .take_while(|&(code, (lower, upper))| code >= lower && code <= upper)
        .count()
}

/// `GetFourByteCharSizeImpl`: the number of bytes a character code below
/// 0x10000 is written with.
fn get_four_byte_char_size_impl(charcode: u32, ranges: &[CodeRange]) -> usize {
    if ranges.is_empty() {
        return 1;
    }

    let codes = [0x00, 0x00, (charcode >> 8) as u8, charcode as u8];
    for offset in 0..codes.len() {
        let codes = &codes[offset..];
        for range in ranges.iter().rev() {
            if range.char_size < codes.len() {
                continue;
            }
            if count_matching(codes, range) == range.char_size {
                return codes.len();
            }
        }
    }
    1
}

/// `CPDF_CMap`: a CMap, predefined or read from a stream of the file.
#[derive(Clone, Debug)]
pub struct CMap {
    loaded: bool,
    vertical: bool,
    charset: CidSet,
    coding_scheme: CodingScheme,
    coding: CidCoding,
    /// `mixed_two_byte_leading_bytes_`
    mixed_two_byte_leading_bytes: [bool; 256],
    /// `mixed_four_byte_leading_ranges_`
    mixed_four_byte_leading_ranges: Vec<CodeRange>,
    /// `direct_charcode_to_cidtable_`: empty, or the CIDs of the codes below
    /// [`DIRECT_MAP_TABLE_SIZE`](Self::DIRECT_MAP_TABLE_SIZE).
    direct_charcode_to_cid_table: Vec<u16>,
    /// `additional_charcode_to_cidmappings_`, by end code.
    additional_charcode_to_cid_mappings: Vec<CidRange>,
    embed_map: Option<&'static cmaps::CMap>,
}

impl CMap {
    /// `kDirectMapTableSize`
    pub const DIRECT_MAP_TABLE_SIZE: usize = 65536;

    fn empty() -> Self {
        CMap {
            loaded: false,
            vertical: false,
            charset: CidSet::Unknown,
            coding_scheme: CodingScheme::TwoBytes,
            coding: CidCoding::Unknown,
            mixed_two_byte_leading_bytes: [false; 256],
            mixed_four_byte_leading_ranges: Vec::new(),
            direct_charcode_to_cid_table: Vec::new(),
            additional_charcode_to_cid_mappings: Vec::new(),
            embed_map: None,
        }
    }

    /// `CPDF_CMap(ByteStringView bsPredefinedName)`: the CMap with a name
    /// such as `Identity-H` or `GBK-EUC-V`. With a name that is not known
    /// the CMap [is not loaded](Self::is_loaded); its codes have two bytes
    /// and are their own CIDs.
    ///
    /// Fonts get theirs from
    /// [`FontGlobals::get_predefined_cmap`], which keeps them.
    pub fn from_predefined_name(predefined_name: impl AsByteStringView) -> Self {
        let predefined_name = predefined_name.as_byte_string_view();
        let mut cmap = CMap::empty();
        cmap.vertical = predefined_name.last() == Some(&b'V');
        if predefined_name == b"Identity-H" || predefined_name == b"Identity-V" {
            cmap.coding = CidCoding::Cid;
            cmap.loaded = true;
            return cmap;
        }

        let Some(map) = get_predefined_cmap(predefined_name) else {
            return cmap;
        };

        cmap.charset = map.charset;
        cmap.coding = map.coding;
        cmap.coding_scheme = map.coding_scheme;
        if cmap.coding_scheme == CodingScheme::MixedTwoBytes {
            cmap.mixed_two_byte_leading_bytes = load_leading_segments(map);
        }
        cmap.embed_map = cmaps::find_embedded_cmap(
            FontGlobals::get_instance().get_embedded_charset(cmap.charset),
            predefined_name,
        );
        cmap.loaded = cmap.embed_map.is_some();
        cmap
    }

    /// `CPDF_CMap(pdfium::span<const uint8_t> spEmbeddedData)`: the CMap in
    /// the decoded data of a stream. PDFium does not count it as
    /// [loaded](Self::is_loaded).
    pub fn from_embedded_data(embedded_data: &[u8]) -> Self {
        let mut cmap = CMap::empty();
        cmap.direct_charcode_to_cid_table = vec![0; Self::DIRECT_MAP_TABLE_SIZE];
        let mut parser = CMapParser::new(&mut cmap);
        let mut syntax = SimpleParser::new(embedded_data);
        loop {
            let word = syntax.get_word();
            if word.is_empty() {
                break;
            }
            parser.parse_word(word);
        }
        parser.finish();
        cmap
    }

    /// `CPDF_CMap::IsLoaded`: whether this is a predefined CMap that PDFium
    /// has. It is false for every embedded one.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// `CPDF_CMap::IsVertWriting`
    pub fn is_vert_writing(&self) -> bool {
        self.vertical
    }

    /// `CPDF_CMap::CIDFromCharCode`: zero if the code has no CID.
    pub fn cid_from_char_code(&self, charcode: u32) -> u16 {
        if self.coding == CidCoding::Cid {
            // `pdfium::truncated_cast<uint16_t>`
            return charcode as u16;
        }
        if let Some(embed_map) = self.embed_map {
            return cmaps::cid_from_char_code(embed_map, charcode);
        }
        if self.direct_charcode_to_cid_table.is_empty() {
            return charcode as u16;
        }

        if let Some(&cid) = self.direct_charcode_to_cid_table.get(charcode as usize) {
            return cid;
        }

        let mappings = &self.additional_charcode_to_cid_mappings;
        let found = mappings.partition_point(|range| range.end_code < charcode);
        match mappings.get(found) {
            // The sum is truncated to 16 bits by the return type.
            Some(range) if range.start_code <= charcode => {
                (range.start_cid as u32).wrapping_add(charcode - range.start_code) as u16
            }
            _ => 0,
        }
    }

    /// `CPDF_CMap::GetNextChar`: reads the character code at `offset` and
    /// moves `offset` behind it. Bytes missing at the end count as zero.
    /// Bytes that are in no code space range give the code 0.
    pub fn get_next_char(&self, string: &[u8], offset: &mut usize) -> u32 {
        let mut next_byte = || match string.get(*offset) {
            Some(&byte) => {
                *offset += 1;
                Some(byte)
            }
            None => None,
        };
        let byte1 = next_byte().unwrap_or(0);
        match self.coding_scheme {
            CodingScheme::OneByte => byte1 as u32,
            CodingScheme::TwoBytes => {
                let byte2 = next_byte().unwrap_or(0);
                256 * byte1 as u32 + byte2 as u32
            }
            CodingScheme::MixedTwoBytes => {
                if !self.mixed_two_byte_leading_bytes[byte1 as usize] {
                    return byte1 as u32;
                }
                let byte2 = next_byte().unwrap_or(0);
                256 * byte1 as u32 + byte2 as u32
            }
            CodingScheme::MixedFourBytes => {
                let mut codes = [byte1, 0, 0, 0];
                let mut char_size = 1;
                loop {
                    match check_four_byte_code_range(
                        &codes[..char_size],
                        &self.mixed_four_byte_leading_ranges,
                    ) {
                        FourByteCheck::None => return 0,
                        FourByteCheck::Complete => {
                            return codes[..char_size]
                                .iter()
                                .fold(0, |charcode, &code| (charcode << 8) + code as u32);
                        }
                        FourByteCheck::Partial => {}
                    }
                    if char_size == codes.len() {
                        return 0;
                    }
                    let Some(byte) = next_byte() else {
                        return 0;
                    };
                    codes[char_size] = byte;
                    char_size += 1;
                }
            }
        }
    }

    /// `CPDF_CMap::GetCharSize`: the number of bytes of a character code.
    pub fn get_char_size(&self, charcode: u32) -> usize {
        match self.coding_scheme {
            CodingScheme::OneByte => 1,
            CodingScheme::TwoBytes => 2,
            CodingScheme::MixedTwoBytes => {
                if charcode < 0x100 {
                    1
                } else {
                    2
                }
            }
            CodingScheme::MixedFourBytes => match charcode {
                0..0x100 => 1,
                0x100..0x10000 => 2,
                0x10000..0x1000000 => 3,
                _ => 4,
            },
        }
    }

    /// `CPDF_CMap::CountChar`: the number of character codes of a string.
    pub fn count_char(&self, string: &[u8]) -> usize {
        match self.coding_scheme {
            CodingScheme::OneByte => string.len(),
            CodingScheme::TwoBytes => string.len().div_ceil(2),
            CodingScheme::MixedTwoBytes => {
                let mut count = 0;
                let mut bytes = string.iter();
                while let Some(&byte) = bytes.next() {
                    count += 1;
                    if self.mixed_two_byte_leading_bytes[byte as usize] {
                        bytes.next();
                    }
                }
                count
            }
            CodingScheme::MixedFourBytes => {
                let mut count = 0;
                let mut offset = 0;
                while offset < string.len() {
                    self.get_next_char(string, &mut offset);
                    count += 1;
                }
                count
            }
        }
    }

    /// `CPDF_CMap::AppendChar`: writes a character code to the end of a
    /// string.
    pub fn append_char(&self, str: &mut ByteString, charcode: u32) {
        let [byte0, byte1, byte2, byte3] = charcode.to_be_bytes();
        match self.coding_scheme {
            CodingScheme::OneByte => str.extend([byte3]),
            CodingScheme::TwoBytes => str.extend([byte2, byte3]),
            CodingScheme::MixedTwoBytes => {
                if charcode < 0x100 && !self.mixed_two_byte_leading_bytes[charcode as usize] {
                    str.extend([byte3]);
                } else {
                    str.extend([byte2, byte3]);
                }
            }
            CodingScheme::MixedFourBytes => match charcode {
                0..0x100 => {
                    let size = get_four_byte_char_size_impl(
                        charcode,
                        &self.mixed_four_byte_leading_ranges,
                    );
                    str.extend(std::iter::repeat_n(0, size - 1));
                    str.extend([byte3]);
                }
                0x100..0x10000 => str.extend([byte2, byte3]),
                0x10000..0x1000000 => str.extend([byte1, byte2, byte3]),
                _ => str.extend([byte0, byte1, byte2, byte3]),
            },
        }
    }

    /// `CPDF_CMap::SetVertical`
    pub fn set_vertical(&mut self, vert: bool) {
        self.vertical = vert;
    }

    /// `CPDF_CMap::SetCodingScheme`
    pub fn set_coding_scheme(&mut self, scheme: CodingScheme) {
        self.coding_scheme = scheme;
    }

    /// `CPDF_CMap::SetAdditionalMappings`: the mappings of codes that the
    /// direct table does not reach. They are used only if codes can have
    /// four bytes.
    pub fn set_additional_mappings(&mut self, mut mappings: Vec<CidRange>) {
        debug_assert!(self.additional_charcode_to_cid_mappings.is_empty());
        if self.coding_scheme != CodingScheme::MixedFourBytes || mappings.is_empty() {
            return;
        }
        // `std::sort`, which PDFium uses, leaves the order of ranges with
        // the same end code open; here the first one of the file stays first.
        mappings.sort_by_key(|range| range.end_code);
        self.additional_charcode_to_cid_mappings = mappings;
    }

    /// `CPDF_CMap::SetMixedFourByteLeadingRanges`
    pub fn set_mixed_four_byte_leading_ranges(&mut self, ranges: Vec<CodeRange>) {
        self.mixed_four_byte_leading_ranges = ranges;
    }

    /// `CPDF_CMap::GetCoding`
    pub fn get_coding(&self) -> CidCoding {
        self.coding
    }

    /// The coding scheme, which PDFium keeps to itself.
    pub fn get_coding_scheme(&self) -> CodingScheme {
        self.coding_scheme
    }

    /// `CPDF_CMap::GetEmbedMap`: the record of a predefined CMap other than
    /// Identity.
    pub fn get_embed_map(&self) -> Option<&'static cmaps::CMap> {
        self.embed_map
    }

    /// `CPDF_CMap::GetCharset`
    pub fn get_charset(&self) -> CidSet {
        self.charset
    }

    /// `CPDF_CMap::SetCharset`
    pub fn set_charset(&mut self, set: CidSet) {
        self.charset = set;
    }

    /// `CPDF_CMap::SetDirectCharcodeToCIDTableRange`: gives the codes from
    /// `start_code` to `end_code` the CIDs from `start_cid` on. Codes that
    /// the table does not have are left out.
    pub fn set_direct_charcode_to_cid_table_range(
        &mut self,
        start_code: u32,
        end_code: u32,
        start_cid: u16,
    ) {
        let table = &mut self.direct_charcode_to_cid_table;
        let end = table.len().min((end_code as usize).saturating_add(1));
        let entries = table.get_mut(start_code as usize..end).unwrap_or_default();
        for (i, entry) in entries.iter_mut().enumerate() {
            // Truncated to 16 bits, as in C++.
            *entry = start_cid.wrapping_add(i as u16);
        }
    }

    /// `CPDF_CMap::IsDirectCharcodeToCIDTableIsEmpty`: whether this is not
    /// an embedded CMap.
    pub fn is_direct_charcode_to_cid_table_is_empty(&self) -> bool {
        self.direct_charcode_to_cid_table.is_empty()
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file; what is compared with the C++
    // is in tests/cxx_reference.rs.

    use super::*;

    fn codes(cmap: &CMap, string: &[u8]) -> Vec<u32> {
        let mut offset = 0;
        let mut codes = Vec::new();
        while offset < string.len() {
            codes.push(cmap.get_next_char(string, &mut offset));
        }
        assert_eq!(offset, string.len());
        assert_eq!(cmap.count_char(string), codes.len());
        codes
    }

    fn appended(cmap: &CMap, charcode: u32) -> Vec<u8> {
        let mut str = ByteString::new();
        cmap.append_char(&mut str, charcode);
        str.into_bytes()
    }

    #[test]
    fn identity() {
        for (name, vertical) in [("Identity-H", false), ("Identity-V", true)] {
            let cmap = CMap::from_predefined_name(name);
            assert!(cmap.is_loaded());
            assert_eq!(cmap.is_vert_writing(), vertical);
            assert_eq!(cmap.get_coding(), CidCoding::Cid);
            assert_eq!(cmap.get_charset(), CidSet::Unknown);
            assert!(cmap.get_embed_map().is_none());
            assert!(cmap.is_direct_charcode_to_cid_table_is_empty());
            assert_eq!(cmap.cid_from_char_code(0x1234), 0x1234);
            assert_eq!(cmap.cid_from_char_code(0x51234), 0x1234);
            assert_eq!(codes(&cmap, b"\x12\x34\x56"), [0x1234, 0x5600]);
            assert_eq!(cmap.get_char_size(5), 2);
            assert_eq!(appended(&cmap, 0x51234), [0x12, 0x34]);
        }
    }

    #[test]
    fn predefined_mixed_two_bytes() {
        let cmap = CMap::from_predefined_name("90ms-RKSJ-H");
        assert!(cmap.is_loaded());
        assert_eq!(cmap.get_charset(), CidSet::Japan1);
        assert_eq!(cmap.get_coding(), CidCoding::Jis);
        // "A", half-width katakana, hiragana "a", and a leading byte alone.
        let string = b"A\xb1\x82\xa0\x82";
        assert_eq!(codes(&cmap, string), [0x41, 0xb1, 0x82a0, 0x8200]);
        assert_eq!(cmap.cid_from_char_code(0x82a0), 843);
        assert_eq!(cmap.get_char_size(0xff), 1);
        assert_eq!(cmap.get_char_size(0x82a0), 2);
        assert_eq!(appended(&cmap, 0x41), [0x41]);
        assert_eq!(appended(&cmap, 0x82), [0x00, 0x82]);
        assert_eq!(appended(&cmap, 0x82a0), [0x82, 0xa0]);
    }

    #[test]
    fn predefined_names() {
        // What is embedded and what has a record is not quite the same.
        for charset in cmaps::Charset::ALL {
            for embedded in cmaps::embedded_charset(charset) {
                let name = embedded.name();
                let cmap = CMap::from_predefined_name(name);
                assert_eq!(cmap.is_loaded(), !name.starts_with("CNS-EUC"), "{name}");
                assert_eq!(cmap.is_vert_writing(), name.ends_with('V'), "{name}");
                if cmap.is_loaded() {
                    assert_eq!(cmap.get_charset(), charset.into(), "{name}");
                    assert!(std::ptr::eq(cmap.get_embed_map().unwrap(), embedded));
                }
            }
        }
        // The record is found, the table is not.
        let cmap = CMap::from_predefined_name("GBK2K-EUC-H");
        assert!(!cmap.is_loaded());
        assert_eq!(cmap.get_charset(), CidSet::Gb1);
        assert_eq!(cmap.get_coding_scheme(), CodingScheme::MixedTwoBytes);
        // Only the end of the name differs: any two bytes are taken off.
        let cmap = CMap::from_predefined_name("GBK-EUCxV");
        assert!(!cmap.is_loaded() && cmap.is_vert_writing());
        assert_eq!(cmap.get_charset(), CidSet::Gb1);

        let cmap = CMap::from_predefined_name("");
        assert!(!cmap.is_loaded() && !cmap.is_vert_writing());
        assert_eq!(cmap.cid_from_char_code(0x12345), 0x2345);
    }

    #[test]
    fn embedded_two_bytes() {
        let cmap = CMap::from_embedded_data(
            b"/WMode 1 def\n\
              1 begincodespacerange <0000> <FFFF> endcodespacerange\n\
              2 begincidrange <0010> <0012> 100 <fffe> <ffff> 65535 endcidrange\n\
              1 begincidchar <0011> 7 endcidchar",
        );
        assert!(!cmap.is_loaded());
        assert!(cmap.is_vert_writing());
        assert!(!cmap.is_direct_charcode_to_cid_table_is_empty());
        assert_eq!(cmap.get_coding_scheme(), CodingScheme::TwoBytes);
        let cids: Vec<u16> = (0xf..=0x13).map(|c| cmap.cid_from_char_code(c)).collect();
        assert_eq!(cids, [0, 100, 7, 102, 0]);
        assert_eq!(cmap.cid_from_char_code(0xfffe), 65535);
        assert_eq!(cmap.cid_from_char_code(0xffff), 0);
        assert_eq!(cmap.cid_from_char_code(0x10010), 0);
    }

    #[test]
    fn embedded_mixed_four_bytes() {
        let cmap = CMap::from_embedded_data(
            b"3 begincodespacerange <00> <80> <8140> <9ffc> <e0000000> <e0ffffff> \
              endcodespacerange\n\
              3 begincidrange <e0000010> <e0000020> 500 <20> <7e> 1 \
              <e0000000> <e0000005> 65534 endcidrange",
        );
        assert_eq!(cmap.get_coding_scheme(), CodingScheme::MixedFourBytes);
        assert_eq!(
            codes(&cmap, b"A\x81\x40\xe0\x00\x00\x11\xff\x42"),
            [0x41, 0x8140, 0xe0000011, 0, 0x42]
        );
        assert_eq!(cmap.cid_from_char_code(0x41), 34);
        assert_eq!(cmap.cid_from_char_code(0xe0000011), 501);
        assert_eq!(cmap.cid_from_char_code(0xe0000003), 1);
        assert_eq!(cmap.cid_from_char_code(0xe0000021), 0);
        assert_eq!(cmap.cid_from_char_code(0xe0000006), 0);
        // A string that ends within a code.
        assert_eq!(codes(&cmap, b"\xe0\x00"), [0]);
        for charcode in [0x41, 0x8140, 0xe0000011] {
            assert_eq!(codes(&cmap, &appended(&cmap, charcode)), [charcode]);
        }
        assert_eq!(cmap.get_char_size(0x123456), 3);
        assert_eq!(cmap.get_char_size(0xe0000011), 4);
    }

    #[test]
    fn append_char_pads_to_the_code_space() {
        let cmap = CMap::from_embedded_data(
            b"2 begincodespacerange <000000> <0000ff> <8000> <ffff> endcodespacerange",
        );
        assert_eq!(appended(&cmap, 0x41), [0, 0, 0x41]);
    }

    #[test]
    fn direct_table_range_stays_in_the_table() {
        let mut cmap = CMap::from_embedded_data(b"");
        cmap.set_direct_charcode_to_cid_table_range(0xffff, u32::MAX, 9);
        assert_eq!(cmap.cid_from_char_code(0xffff), 9);
        cmap.set_direct_charcode_to_cid_table_range(5, 4, 9);
        assert_eq!(cmap.cid_from_char_code(5), 0);
        // There is no table to write to.
        let mut cmap = CMap::from_predefined_name("Identity-H");
        cmap.set_direct_charcode_to_cid_table_range(0, 10, 9);
        assert!(cmap.is_direct_charcode_to_cid_table_is_empty());
    }
}
