// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_cid2unicodemap.cpp,
// cpdf_cid2unicodemap.h

//! From CIDs to Unicode.

use crate::cid_set::CidSet;

/// `CPDF_CID2UnicodeMap`: the Unicode values of the CIDs of a character
/// collection.
///
/// The tables are compiled in, so the map is no more than the name of the
/// collection and is copied where PDFium passes a pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cid2UnicodeMap {
    charset: CidSet,
}

impl Cid2UnicodeMap {
    /// `CPDF_CID2UnicodeMap(CIDSet charset)`
    pub const fn new(charset: CidSet) -> Self {
        Cid2UnicodeMap { charset }
    }

    /// `CPDF_CID2UnicodeMap::IsLoaded`: whether there is a table for the
    /// collection. There is none for [`CidSet::Unicode`], although
    /// [`unicode_from_cid`](Self::unicode_from_cid) works for it.
    pub const fn is_loaded(&self) -> bool {
        self.charset.charset().is_some()
    }

    /// `CPDF_CID2UnicodeMap::UnicodeFromCID`: zero if the CID has no Unicode
    /// value.
    pub fn unicode_from_cid(&self, cid: u16) -> u32 {
        if self.charset == CidSet::Unicode {
            return cid as u32;
        }
        self.charset
            .charset()
            .map_or(0, |charset| cmaps::unicode_from_cid(charset, cid) as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_from_cid() {
        let japan1 = Cid2UnicodeMap::new(CidSet::Japan1);
        assert!(japan1.is_loaded());
        // The .notdef glyph.
        assert_eq!(japan1.unicode_from_cid(0), 0xfffd);
        assert_eq!(japan1.unicode_from_cid(1), 0x20);
        assert_eq!(japan1.unicode_from_cid(34), 'A' as u32);
        assert_eq!(japan1.unicode_from_cid(843), 0x3042);
        assert_eq!(japan1.unicode_from_cid(0xffff), 0);

        for charset in [CidSet::Gb1, CidSet::Cns1, CidSet::Korea1] {
            let map = Cid2UnicodeMap::new(charset);
            assert!(map.is_loaded());
            assert_eq!(map.unicode_from_cid(1), 0x20, "{charset:?}");
        }
    }

    #[test]
    fn sets_without_a_table() {
        let unicode = Cid2UnicodeMap::new(CidSet::Unicode);
        assert!(!unicode.is_loaded());
        assert_eq!(unicode.unicode_from_cid(0x4e00), 0x4e00);
        assert_eq!(unicode.unicode_from_cid(0xd800), 0xd800);

        let unknown = Cid2UnicodeMap::new(CidSet::Unknown);
        assert!(!unknown.is_loaded());
        assert_eq!(unknown.unicode_from_cid(1), 0);
    }
}
