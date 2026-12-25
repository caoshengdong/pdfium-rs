// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/cmaps/fpdf_cmaps.cpp, fpdf_cmaps.h

//! The record of an embedded CMap and the lookups through it.

use crate::embedded::{Charset, embedded_charset};
use crate::word_table::WordTable;

/// `fxcmap::DWordCIDMap`: a range of character codes above `0xFFFF` that
/// share their high word, and the CID of the first of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DWordCidMap {
    pub hi_word: u16,
    pub lo_word_low: u16,
    pub lo_word_high: u16,
    pub cid: u16,
}

/// `SingleCmap`: one character code and its CID, an entry of a word map of
/// type [`CMapType::Single`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SingleCmap {
    pub code: u16,
    pub cid: u16,
}

/// `RangeCmap`: a range of character codes and the CID of the first of
/// them, an entry of a word map of type [`CMapType::Range`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RangeCmap {
    pub low: u16,
    pub high: u16,
    pub cid: u16,
}

/// `fxcmap::CMap::Type`: what the entries of a word map are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CMapType {
    /// `kSingle`: [`SingleCmap`] entries, two words each.
    Single,
    /// `kRange`: [`RangeCmap`] entries, three words each.
    Range,
}

/// `fxcmap::CMap`: one predefined CMap as PDFium embeds it.
///
/// The map for character codes up to `0xFFFF` is the word map, the one for
/// larger codes the double word map. A CMap that is built on another one
/// (`usecmap` in the CMap file) names it by `use_offset`, the distance to
/// that record in the array of its character collection; a code that this
/// record does not map is looked up there.
///
/// The records exist only as the statics of this crate
/// ([`GB1_CMAPS`](crate::GB1_CMAPS) and its siblings).
#[derive(Debug)]
pub struct CMap {
    name: &'static str,
    word_map: WordTable,
    dword_map: Option<WordTable>,
    word_count: u16,
    dword_count: u16,
    word_map_type: CMapType,
    use_offset: i8,
    // Where the record is. C++ steps from a record to the one it uses with
    // pointer arithmetic; here the record knows its array and its index.
    charset: Charset,
    index: u8,
}

impl CMap {
    #[allow(clippy::too_many_arguments)]
    pub(crate) const fn new(
        name: &'static str,
        word_map: &'static [u8],
        dword_map: Option<&'static [u8]>,
        word_count: u16,
        dword_count: u16,
        word_map_type: CMapType,
        use_offset: i8,
        charset: Charset,
        index: u8,
    ) -> Self {
        Self {
            name,
            word_map: WordTable::new(word_map),
            dword_map: match dword_map {
                Some(bytes) => Some(WordTable::new(bytes)),
                None => None,
            },
            word_count,
            dword_count,
            word_map_type,
            use_offset,
            charset,
            index,
        }
    }

    /// `name_`: the name of the CMap, for example `GBK-EUC-H`.
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// `word_map_`: the words of the map for codes up to `0xFFFF`.
    pub const fn word_map(&self) -> WordTable {
        self.word_map
    }

    /// `dword_map_`: the words of the map for codes above `0xFFFF`, four to
    /// an entry, if the CMap has such codes.
    pub const fn dword_map(&self) -> Option<WordTable> {
        self.dword_map
    }

    /// `word_count_`: the number of entries of the word map.
    pub const fn word_count(&self) -> u16 {
        self.word_count
    }

    /// `dword_count_`: the number of entries of the double word map.
    pub const fn dword_count(&self) -> u16 {
        self.dword_count
    }

    /// `word_map_type_`: the kind of entry of the word map.
    pub const fn word_map_type(&self) -> CMapType {
        self.word_map_type
    }

    /// `use_offset_`: the distance, in records, to the CMap this one is
    /// built on; zero if there is none.
    pub const fn use_offset(&self) -> i8 {
        self.use_offset
    }

    /// The character collection in whose array the record is.
    pub const fn charset(&self) -> Charset {
        self.charset
    }

    /// The index of the record in the array of its character collection.
    pub const fn index(&self) -> usize {
        self.index as usize
    }

    /// `FindNextCMap`: the CMap this one is built on.
    pub fn find_next_cmap(&self) -> Option<&'static CMap> {
        if self.use_offset == 0 {
            return None;
        }
        let index = (self.index as isize).checked_add(self.use_offset as isize)?;
        embedded_charset(self.charset).get(usize::try_from(index).ok()?)
    }

    /// `GetSingleCmapSpan`: entry `index` of the word map, read as a
    /// [`SingleCmap`].
    pub fn single_cmap(&self, index: usize) -> Option<SingleCmap> {
        if index >= self.word_count as usize {
            return None;
        }
        let at = index.checked_mul(2)?;
        Some(SingleCmap {
            code: self.word_map.get(at)?,
            cid: self.word_map.get(at + 1)?,
        })
    }

    /// `GetRangeCmapSpan`: entry `index` of the word map, read as a
    /// [`RangeCmap`].
    pub fn range_cmap(&self, index: usize) -> Option<RangeCmap> {
        if index >= self.word_count as usize {
            return None;
        }
        let at = index.checked_mul(3)?;
        Some(RangeCmap {
            low: self.word_map.get(at)?,
            high: self.word_map.get(at + 1)?,
            cid: self.word_map.get(at + 2)?,
        })
    }

    /// `GetDWordCIDMapCmapSpan`: entry `index` of the double word map.
    pub fn dword_cid_map(&self, index: usize) -> Option<DWordCidMap> {
        if index >= self.dword_count as usize {
            return None;
        }
        let map = self.dword_map?;
        let at = index.checked_mul(4)?;
        Some(DWordCidMap {
            hi_word: map.get(at)?,
            lo_word_low: map.get(at + 1)?,
            lo_word_high: map.get(at + 2)?,
            cid: map.get(at + 3)?,
        })
    }

    /// The entries of the word map as [`SingleCmap`]s, in table order.
    pub fn single_cmaps(&self) -> impl Iterator<Item = SingleCmap> + '_ {
        let (entries, _) = self.word_map.bytes().as_chunks::<4>();
        entries
            .iter()
            .take(self.word_count as usize)
            .map(|entry| SingleCmap {
                code: u16::from_le_bytes([entry[0], entry[1]]),
                cid: u16::from_le_bytes([entry[2], entry[3]]),
            })
    }

    /// The entries of the word map as [`RangeCmap`]s, in table order.
    pub fn range_cmaps(&self) -> impl Iterator<Item = RangeCmap> + '_ {
        let (entries, _) = self.word_map.bytes().as_chunks::<6>();
        entries
            .iter()
            .take(self.word_count as usize)
            .map(|entry| RangeCmap {
                low: u16::from_le_bytes([entry[0], entry[1]]),
                high: u16::from_le_bytes([entry[2], entry[3]]),
                cid: u16::from_le_bytes([entry[4], entry[5]]),
            })
    }

    /// The entries of the double word map, in table order.
    pub fn dword_cid_maps(&self) -> impl Iterator<Item = DWordCidMap> + '_ {
        let bytes = self.dword_map.map_or(&[][..], |map| map.bytes());
        let (entries, _) = bytes.as_chunks::<8>();
        entries
            .iter()
            .take(self.dword_count as usize)
            .map(|entry| DWordCidMap {
                hi_word: u16::from_le_bytes([entry[0], entry[1]]),
                lo_word_low: u16::from_le_bytes([entry[2], entry[3]]),
                lo_word_high: u16::from_le_bytes([entry[4], entry[5]]),
                cid: u16::from_le_bytes([entry[6], entry[7]]),
            })
    }

    /// `fxcmap::CIDFromCharCode`: see [`cid_from_char_code`].
    pub fn cid_from_char_code(&self, charcode: u32) -> u16 {
        cid_from_char_code(self, charcode)
    }

    /// `fxcmap::CharCodeFromCID`: see [`char_code_from_cid`].
    pub fn char_code_from_cid(&self, cid: u16) -> u32 {
        char_code_from_cid(self, cid)
    }
}

/// `std::lower_bound` over the indices `0..count`: the first index for
/// which `less` is false, `count` if there is none.
///
/// Written out, in the form the C++ standard libraries use, instead of
/// `partition_point`, so that the result is the one PDFium gets even where
/// a table is not sorted the way the comparison assumes.
fn lower_bound(count: usize, less: impl Fn(usize) -> bool) -> usize {
    let mut first = 0;
    let mut len = count;
    while len > 0 {
        let half = len / 2;
        let middle = first + half;
        if less(middle) {
            first = middle + 1;
            len -= half + 1;
        } else {
            len = half;
        }
    }
    first
}

/// `CIDFromCharCodeForDword`: the CID of a character code above `0xFFFF`.
fn cid_from_char_code_for_dword(cmap: &CMap, charcode: u32) -> u16 {
    let hiword = (charcode >> 16) as u16;
    let loword = charcode as u16;
    let mut cmap = Some(cmap);
    while let Some(current) = cmap {
        if current.dword_map.is_some() {
            let count = current.dword_count as usize;
            let found = lower_bound(count, |i| match current.dword_cid_map(i) {
                Some(element) if element.hi_word != hiword => element.hi_word < hiword,
                Some(element) => element.lo_word_high < loword,
                None => false,
            });
            // As in PDFium, the high word of the entry found is not
            // compared again: only the low word has to lie in its range.
            if let Some(found) = current.dword_cid_map(found)
                && loword >= found.lo_word_low
                && loword <= found.lo_word_high
            {
                // The sum is truncated to 16 bits by the return type.
                return found
                    .cid
                    .wrapping_add(loword)
                    .wrapping_sub(found.lo_word_low);
            }
        }
        cmap = current.find_next_cmap();
    }
    0
}

/// `fxcmap::CIDFromCharCode`: the CID that `cmap`, or the first of the
/// CMaps it is built on that knows the code, gives to `charcode`; zero if
/// none of them maps it.
pub fn cid_from_char_code(cmap: &CMap, charcode: u32) -> u16 {
    if charcode >> 16 != 0 {
        return cid_from_char_code_for_dword(cmap, charcode);
    }

    let loword = charcode as u16;
    let mut cmap = Some(cmap);
    while let Some(current) = cmap {
        let count = current.word_count as usize;
        match current.word_map_type {
            CMapType::Single => {
                let found = lower_bound(count, |i| {
                    current
                        .single_cmap(i)
                        .is_some_and(|element| element.code < loword)
                });
                if let Some(found) = current.single_cmap(found)
                    && found.code == loword
                {
                    return found.cid;
                }
            }
            CMapType::Range => {
                let found = lower_bound(count, |i| {
                    current
                        .range_cmap(i)
                        .is_some_and(|element| element.high < loword)
                });
                if let Some(found) = current.range_cmap(found)
                    && loword >= found.low
                    && loword <= found.high
                {
                    // The sum is truncated to 16 bits by the return type.
                    return found.cid.wrapping_add(loword).wrapping_sub(found.low);
                }
            }
        }
        cmap = current.find_next_cmap();
    }
    0
}

/// `fxcmap::CharCodeFromCID`: the first character code, in table order,
/// that `cmap` or one of the CMaps it is built on maps to `cid`; zero if
/// there is none.
///
/// As in PDFium, only the word maps are searched, so the result is never
/// above `0xFFFF`.
pub fn char_code_from_cid(cmap: &CMap, cid: u16) -> u32 {
    let mut cmap = Some(cmap);
    while let Some(current) = cmap {
        match current.word_map_type {
            CMapType::Single => {
                for single in current.single_cmaps() {
                    if single.cid == cid {
                        return single.code as u32;
                    }
                }
            }
            CMapType::Range => {
                // C++ computes these in `int`, where nothing wraps.
                let cid = cid as i32;
                for range in current.range_cmaps() {
                    let first = range.cid as i32;
                    let low = range.low as i32;
                    if cid >= first && cid <= first + range.high as i32 - low {
                        return (low + cid - first) as u32;
                    }
                }
            }
        }
        cmap = current.find_next_cmap();
    }
    0
}

#[cfg(test)]
mod tests {
    use super::lower_bound;

    #[test]
    fn lower_bound_matches_partition_point_on_sorted_input() {
        let values = [1u16, 3, 3, 7, 9, 9, 9, 12];
        for count in 0..=values.len() {
            for key in 0..14u16 {
                let expected = values[..count].partition_point(|v| *v < key);
                assert_eq!(
                    lower_bound(count, |i| values[i] < key),
                    expected,
                    "{count} {key}"
                );
            }
        }
    }
}
