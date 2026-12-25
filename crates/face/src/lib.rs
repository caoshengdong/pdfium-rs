// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// PDFium does not read font files: it asks FreeType, through `CFX_Face`
// (core/fxge/cfx_face.h) and core/fxge/freetype/fx_freetype.h. This crate
// answers the same questions. It is not a port of FreeType, except for the
// hints of CFF fonts (cff_hints.rs), and the rest was written without its
// source: the font formats are read from their specifications
// (the OpenType specification, Adobe's Technical Notes #5176 "The Compact
// Font Format Specification", #5177 "The Type 2 Charstring Format", #5015
// "Type 1 Font Format Supplement" and the book "Adobe Type 1 Font Format"),
// and where a specification leaves the answer open, or a font is damaged,
// the answer is the one FreeType gives, because PDFium is written against
// it.

//! Font files for pdfium-rs: what PDFium asks of FreeType (core/fxge/cfx_face), answered in Rust.
//!
//! [`Face`] is one font of a font file: TrueType and OpenType fonts (with
//! `glyf`, `CFF ` or `CFF2` outlines, alone or in a collection), CFF fonts
//! without an sfnt around them, and Type 1 fonts (PFA and PFB), with
//! multiple master designs. Its methods have the names of `CFX_Face`'s and
//! give what FreeType gives PDFium: lengths in font units (or 26.6 pixels
//! where a glyph is loaded scaled), y going up, outlines as points with
//! tags in an [`Outline`].
//!
//! [`Face::load_glyph_hinted`] fits the glyphs of TrueType fonts to the pixel
//! grid by running their instructions, as FreeType's interpreter version 40
//! does, and those of CFF fonts by their hints, as its Adobe engine does. The
//! hints of Type 1 fonts are not applied, and there are no bitmap fonts.

mod cff;
mod cff2;
mod cff_hints;
mod charstring;
mod face;
pub mod fixed;
mod interp;
pub mod outline;
mod psnames;
mod pstables;
mod sfnt;
mod type1;

pub use face::{
    ADOBE_ENCODING_CUSTOM, ADOBE_ENCODING_EXPERT, ADOBE_ENCODING_LATIN1, ADOBE_ENCODING_STANDARD, CharCodeAndIndex,
    CharMapIdPair, Face, FaceData, FontEncoding, FontFormat, Glyph, GlyphMetrics, MAC_ENCODING_ROMAN, MmAxis, MmVar,
    Os2, PLATFORM_ADOBE, PLATFORM_APPLE_UNICODE, PLATFORM_CUSTOM, PLATFORM_ISO, PLATFORM_MAC, PLATFORM_WINDOWS,
    WINDOWS_ENCODING_BIG5, WINDOWS_ENCODING_JOHAB, WINDOWS_ENCODING_PRC, WINDOWS_ENCODING_SJIS,
    WINDOWS_ENCODING_SYMBOL, WINDOWS_ENCODING_UCS4, WINDOWS_ENCODING_UNICODE, WINDOWS_ENCODING_WANSUNG,
    normalize_font_metric,
};
pub use interp::DropOutMode;
pub use outline::{BBox, FixedMatrix, InvalidOutline, Orientation, Outline, OutlineSink, PointTag, Segment, Vector};
pub use psnames::{UnicodeFromName, VARIANT_BIT};
