// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com

//! PDFium's predefined CMaps (core/fpdfapi/cmaps).
//!
//! A PDF may name one of Adobe's predefined CMaps (`GBK-EUC-H`,
//! `90ms-RKSJ-H`, `UniJIS-UCS2-H`, ...) instead of embedding it. PDFium
//! compiles those maps in, in a compact form, for the four CJK character
//! collections: for each a list of [`CMap`] records, which map character
//! codes to CIDs, and one table that gives the Unicode value of each CID.
//!
//! - [`embedded_charset`] and [`find_embedded_cmap`] find a record by
//!   character collection and name; the lists are also the statics
//!   [`GB1_CMAPS`], [`CNS1_CMAPS`], [`JAPAN1_CMAPS`] and [`KOREA1_CMAPS`].
//! - [`cid_from_char_code`] and [`char_code_from_cid`] look a code or a CID
//!   up in a record and the records it is built on.
//! - [`embedded_to_unicode`] and [`unicode_from_cid`] give the Unicode value
//!   of a CID; [`embedded_unicode_from_charcode`] and
//!   [`embedded_charcode_from_unicode`] combine the two steps.
//! - [`table`] gives any single table of PDFium by its C++ symbol.
//!
//! The numbers are not Rust literals. `tools/gen_cmaps.py` reads them from
//! a PDFium checkout and writes them to `data/` as 16-bit little-endian
//! words, which are compiled in with `include_bytes!` and decoded when they
//! are read ([`WordTable`]). `data/manifest.txt` has the length and a
//! checksum of each table, which the tests recompute; `data/cxx_reference.txt`
//! has what PDFium's own C++ gives for the tables and for the lookups, made
//! by `tools/verify_data_cxx.py`.

mod embedded;
mod fpdf_cmaps;
#[rustfmt::skip]
mod tables;
mod word_table;

pub use embedded::{
    Charset, embedded_charcode_from_unicode, embedded_charset, embedded_to_unicode,
    embedded_unicode_from_charcode, find_embedded_cmap, unicode_from_cid,
};
pub use fpdf_cmaps::{
    CMap, CMapType, DWordCidMap, RangeCmap, SingleCmap, char_code_from_cid, cid_from_char_code,
};
pub use tables::{
    CNS1_CID2UNICODE_5, CNS1_CMAPS, GB1_CID2UNICODE_5, GB1_CMAPS, JAPAN1_CID2UNICODE_4,
    JAPAN1_CMAPS, KOREA1_CID2UNICODE_2, KOREA1_CMAPS,
};
pub use word_table::WordTable;

/// A table of PDFium by the name it has in C++, for example `kGBK_EUC_H_2`,
/// `kGBK2K_H_5_DWord` or `kGB1CID2Unicode_5`.
pub fn table(symbol: &str) -> Option<WordTable> {
    tables::TABLES
        .iter()
        .find(|(name, _)| *name == symbol)
        .map(|&(_, table)| table)
}

/// The C++ names of all tables, in the order of `data/manifest.txt`.
pub fn table_symbols() -> impl Iterator<Item = &'static str> {
    tables::TABLES.iter().map(|&(name, _)| name)
}
