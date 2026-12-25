// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! PDFium's PDF fonts (core/fpdfapi/font).
//!
//! # Fonts
//!
//! [`Font`] is the font of a font dictionary: [`Font::create`]. The modules
//! [`font`], [`type1_font`], [`true_type_font`], [`type3_font`],
//! [`type3_char`] and [`cid_font`] have the classes of PDFium behind it.
//! [`StockFontArray`] has the standard fonts for text without a font.
//!
//! The glyphs of Type 3 fonts are content streams, which the page layer
//! above this crate reads: it implements [`FormFactoryIface`] and
//! [`FormIface`].
//!
//! # From codes to characters
//!
//! What a string of a content stream means depends on the font it is shown
//! with. The modules here take it apart and translate it:
//!
//! - [`cmap`]: [`CMap`], which splits the string of a composite font into
//!   character codes and gives each its CID, and [`cmap_parser`], which
//!   reads a CMap embedded in the file.
//! - [`cid2unicode_map`]: [`Cid2UnicodeMap`], the Unicode value of a CID of
//!   one of Adobe's character collections ([`CidSet`]).
//! - [`to_unicode_map`]: [`ToUnicodeMap`], a font's `/ToUnicode` stream.
//! - [`font_encoding`]: the predefined encodings of simple fonts, by Unicode
//!   value and by glyph name.
//! - [`font_globals`]: [`FontGlobals`], where the predefined CMaps are kept
//!   once they were asked for.
//!
//! # Characters
//!
//! PDFium's `wchar_t`, which on Linux and macOS has 32 bits, is `u32` where
//! it stands alone: the tables can hold values that are no `char`. A
//! `WideString` is a `String`, as everywhere in this port. Where PDFium
//! returns `CPDF_Font::kInvalidCharCode`, the functions here return `None`.

pub mod cid2unicode_map;
pub mod cid_font;
#[rustfmt::skip]
mod cid_font_tables;
pub mod cid_set;
pub mod cmap;
pub mod cmap_parser;
mod face_based_simple_font;
pub mod font;
pub mod font_encoding;
#[rustfmt::skip]
mod font_encoding_tables;
pub mod font_globals;
mod simple_font;
pub mod stock_font_array;
pub mod to_unicode_map;
pub mod true_type_font;
pub mod type1_font;
pub mod type3_char;
pub mod type3_font;

pub use cid_font::{CidFont, CidTransform};
pub use cid_set::CidSet;
pub use cid2unicode_map::Cid2UnicodeMap;
pub use cmap::{CMap, CidCoding, CodingScheme};
pub use cmap_parser::CMapParser;
pub use font::{Font, FormFactoryIface, FormIface};
pub use font_encoding::{
    FontEncoding, PdfFontEncoding, char_code_from_unicode_for_encoding,
    char_name_from_predefined_char_set, unicode_from_apple_roman_char_code,
    unicodes_for_predefined_char_set,
};
pub use font_globals::FontGlobals;
pub use stock_font_array::StockFontArray;
pub use to_unicode_map::ToUnicodeMap;
pub use true_type_font::TrueTypeFont;
pub use type1_font::Type1Font;
pub use type3_char::Type3Char;
pub use type3_font::Type3Font;
