// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_fontglobals.cpp, cpdf_fontglobals.h
// (the embedded maps), cpdf_cmap.cpp (FindEmbeddedCMap), cpdf_cid2unicodemap.cpp
// and cpdf_cidfont.cpp (the lookups through the embedded CID to Unicode tables)

//! The embedded tables by character collection, and the lookups that go
//! through them.
//!
//! In PDFium `CPDF_FontGlobals` holds these tables in arrays indexed by
//! `CIDSet`, filled once by `LoadEmbeddedMaps`. Here they are constants, so
//! the functions of `CPDF_FontGlobals` that hand them out are free functions.

use crate::fpdf_cmaps::{CMap, char_code_from_cid, cid_from_char_code};
use crate::tables;
use crate::word_table::WordTable;

/// The character collections PDFium embeds CMaps for: the values of
/// `CIDSet` that `CPDF_FontGlobals::LoadEmbeddedMaps` fills in.
///
/// `CIDSet` itself, with `kUnknown` and `kUnicode`, belongs to the font
/// code; those two have no embedded tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Charset {
    /// `CIDSet::kGB1`: Adobe-GB1, simplified Chinese.
    Gb1,
    /// `CIDSet::kCNS1`: Adobe-CNS1, traditional Chinese.
    Cns1,
    /// `CIDSet::kJapan1`: Adobe-Japan1.
    Japan1,
    /// `CIDSet::kKorea1`: Adobe-Korea1.
    Korea1,
}

impl Charset {
    /// The four collections, in the order of `CIDSet`.
    pub const ALL: [Charset; 4] = [
        Charset::Gb1,
        Charset::Cns1,
        Charset::Japan1,
        Charset::Korea1,
    ];

    /// The ordering of the collection as Adobe writes it: `GB1`, `CNS1`,
    /// `Japan1` or `Korea1`. It is also the name of PDFium's directory.
    pub const fn ordering(self) -> &'static str {
        match self {
            Charset::Gb1 => "GB1",
            Charset::Cns1 => "CNS1",
            Charset::Japan1 => "Japan1",
            Charset::Korea1 => "Korea1",
        }
    }
}

/// `CPDF_FontGlobals::GetEmbeddedCharset`: the CMaps embedded for a
/// character collection.
pub const fn embedded_charset(charset: Charset) -> &'static [CMap] {
    match charset {
        Charset::Gb1 => &tables::GB1_CMAPS,
        Charset::Cns1 => &tables::CNS1_CMAPS,
        Charset::Japan1 => &tables::JAPAN1_CMAPS,
        Charset::Korea1 => &tables::KOREA1_CMAPS,
    }
}

/// `CPDF_FontGlobals::GetEmbeddedToUnicode`: the Unicode value of each CID
/// of a character collection, indexed by CID.
pub const fn embedded_to_unicode(charset: Charset) -> WordTable {
    match charset {
        Charset::Gb1 => tables::GB1_CID2UNICODE_5,
        Charset::Cns1 => tables::CNS1_CID2UNICODE_5,
        Charset::Japan1 => tables::JAPAN1_CID2UNICODE_4,
        Charset::Korea1 => tables::KOREA1_CID2UNICODE_2,
    }
}

/// `FindEmbeddedCMap`: the first of `cmaps` with the given name.
///
/// The name is compared as bytes and exactly. `Identity-H` and `Identity-V`
/// are not among the embedded CMaps: `CPDF_CMap` handles them before it
/// comes here.
pub fn find_embedded_cmap(cmaps: &'static [CMap], name: impl AsRef<[u8]>) -> Option<&'static CMap> {
    let name = name.as_ref();
    cmaps.iter().find(|cmap| cmap.name().as_bytes() == name)
}

/// `CPDF_CID2UnicodeMap::UnicodeFromCID`, for a collection with an embedded
/// table: the Unicode value of a CID, zero if the table does not reach it.
pub fn unicode_from_cid(charset: Charset, cid: u16) -> u16 {
    embedded_to_unicode(charset).get(cid as usize).unwrap_or(0)
}

/// `EmbeddedUnicodeFromCharcode`: the Unicode value of a character code,
/// through the CID that `embed_map` gives it; zero if there is none.
pub fn embedded_unicode_from_charcode(embed_map: &CMap, charset: Charset, charcode: u32) -> u16 {
    let cid = cid_from_char_code(embed_map, charcode);
    if cid == 0 {
        return 0;
    }
    unicode_from_cid(charset, cid)
}

/// `EmbeddedCharcodeFromUnicode`: the character code that `embed_map` has
/// for the first CID with the given Unicode value that it has a code for.
/// `None` stands for `CPDF_Font::kInvalidCharCode`.
pub fn embedded_charcode_from_unicode(
    embed_map: &CMap,
    charset: Charset,
    unicode: u32,
) -> Option<u32> {
    embedded_to_unicode(charset)
        .iter()
        .enumerate()
        .filter(|&(_, value)| value as u32 == unicode)
        // The index is the CID; C++ passes it as `uint16_t`.
        .map(|(cid, _)| char_code_from_cid(embed_map, cid as u16))
        .find(|&charcode| charcode != 0)
}
