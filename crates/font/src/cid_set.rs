// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_cidfont.h (CIDSet)

//! The character collections.

use cmaps::Charset;

/// `CIDSet`: the character collection that the CIDs of a font belong to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CidSet {
    /// `kUnknown`
    #[default]
    Unknown,
    /// `kGB1`: Adobe-GB1, simplified Chinese.
    Gb1,
    /// `kCNS1`: Adobe-CNS1, traditional Chinese.
    Cns1,
    /// `kJapan1`: Adobe-Japan1.
    Japan1,
    /// `kKorea1`: Adobe-Korea1.
    Korea1,
    /// `kUnicode`: the CIDs are Unicode values.
    Unicode,
}

impl CidSet {
    /// The collection as the embedded tables of the `cmaps` crate know it;
    /// `None` for the two that have no tables. The four that have some are
    /// those of `IsValidEmbeddedCharcodeFromUnicodeCharset`.
    pub const fn charset(self) -> Option<Charset> {
        match self {
            CidSet::Gb1 => Some(Charset::Gb1),
            CidSet::Cns1 => Some(Charset::Cns1),
            CidSet::Japan1 => Some(Charset::Japan1),
            CidSet::Korea1 => Some(Charset::Korea1),
            CidSet::Unknown | CidSet::Unicode => None,
        }
    }
}

impl From<Charset> for CidSet {
    fn from(charset: Charset) -> Self {
        match charset {
            Charset::Gb1 => CidSet::Gb1,
            Charset::Cns1 => CidSet::Cns1,
            Charset::Japan1 => CidSet::Japan1,
            Charset::Korea1 => CidSet::Korea1,
        }
    }
}
