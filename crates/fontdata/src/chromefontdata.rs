// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/fontdata/chromefontdata/chromefontdata.h and the
// sixteen Foxit*.cpp beside it; core/fxge/cfx_standardfont.cpp (kFoxitFonts,
// kGenericSansFont, kGenericSerifFont, GetFontData, GetGenericSansFontData,
// GetGenericSerifFontData)

//! The fonts PDFium carries for documents that do not embed theirs.
//!
//! Each font is a complete font file, kept in `data/fonts/` exactly as
//! PDFium has it in a byte array, and compiled in with `include_bytes!`.
//! `tools/gen_fontdata.py` writes those files from a PDFium checkout.
//!
//! There are two kinds of file, told apart by their first bytes:
//!
//! - The fourteen fonts that stand in for the standard 14 fonts of PDF are
//!   bare **CFF** (Compact Font Format, "Type 1C") font programs: they start
//!   with the CFF header `01 00 04 <offset size>` and the Name INDEX, not
//!   with an `OTTO` or other sfnt wrapper. Each holds one font, named
//!   `ChromFixedOTF`, `ChromSansOTF-Bold`, `ChromSerifOTF-Italic` and so on.
//! - The two generic fonts are **PFB** (Printer Font Binary) files: a Type 1
//!   font program in the segments `80 01` (ASCII), `80 02` (binary, the
//!   encrypted part), `80 01`, `80 03` (end). They start with
//!   `80 01 <length> %!PS-AdobeFont-1.0:` and are multiple master fonts
//!   (`ChromeSansMM`, `ChromeSerifMM`), from which PDFium makes a substitute
//!   of any weight and width.

/// `kFoxitFixedFontData`: stands in for Courier. CFF.
pub static FOXIT_FIXED_FONT_DATA: [u8; 17597] = *include_bytes!("../data/fonts/FoxitFixed.cff");
/// `kFoxitFixedBoldFontData`: stands in for Courier-Bold. CFF.
pub static FOXIT_FIXED_BOLD_FONT_DATA: [u8; 18055] =
    *include_bytes!("../data/fonts/FoxitFixedBold.cff");
/// `kFoxitFixedBoldItalicFontData`: stands in for Courier-BoldOblique. CFF.
pub static FOXIT_FIXED_BOLD_ITALIC_FONT_DATA: [u8; 19151] =
    *include_bytes!("../data/fonts/FoxitFixedBoldItalic.cff");
/// `kFoxitFixedItalicFontData`: stands in for Courier-Oblique. CFF.
pub static FOXIT_FIXED_ITALIC_FONT_DATA: [u8; 18746] =
    *include_bytes!("../data/fonts/FoxitFixedItalic.cff");
/// `kFoxitSansFontData`: stands in for Helvetica. CFF.
pub static FOXIT_SANS_FONT_DATA: [u8; 15025] = *include_bytes!("../data/fonts/FoxitSans.cff");
/// `kFoxitSansBoldFontData`: stands in for Helvetica-Bold. CFF.
pub static FOXIT_SANS_BOLD_FONT_DATA: [u8; 16344] =
    *include_bytes!("../data/fonts/FoxitSansBold.cff");
/// `kFoxitSansBoldItalicFontData`: stands in for Helvetica-BoldOblique. CFF.
pub static FOXIT_SANS_BOLD_ITALIC_FONT_DATA: [u8; 16418] =
    *include_bytes!("../data/fonts/FoxitSansBoldItalic.cff");
/// `kFoxitSansItalicFontData`: stands in for Helvetica-Oblique. CFF.
pub static FOXIT_SANS_ITALIC_FONT_DATA: [u8; 16339] =
    *include_bytes!("../data/fonts/FoxitSansItalic.cff");
/// `kFoxitSerifFontData`: stands in for Times-Roman. CFF.
pub static FOXIT_SERIF_FONT_DATA: [u8; 19469] = *include_bytes!("../data/fonts/FoxitSerif.cff");
/// `kFoxitSerifBoldFontData`: stands in for Times-Bold. CFF.
pub static FOXIT_SERIF_BOLD_FONT_DATA: [u8; 19395] =
    *include_bytes!("../data/fonts/FoxitSerifBold.cff");
/// `kFoxitSerifBoldItalicFontData`: stands in for Times-BoldItalic. CFF.
pub static FOXIT_SERIF_BOLD_ITALIC_FONT_DATA: [u8; 20733] =
    *include_bytes!("../data/fonts/FoxitSerifBoldItalic.cff");
/// `kFoxitSerifItalicFontData`: stands in for Times-Italic. CFF.
pub static FOXIT_SERIF_ITALIC_FONT_DATA: [u8; 21227] =
    *include_bytes!("../data/fonts/FoxitSerifItalic.cff");
/// `kFoxitSymbolFontData`: stands in for Symbol. CFF.
pub static FOXIT_SYMBOL_FONT_DATA: [u8; 16729] = *include_bytes!("../data/fonts/FoxitSymbol.cff");
/// `kFoxitDingbatsFontData`: stands in for ZapfDingbats. CFF.
pub static FOXIT_DINGBATS_FONT_DATA: [u8; 29513] =
    *include_bytes!("../data/fonts/FoxitDingbats.cff");
/// `kFoxitSerifMMFontData`: the generic serif font. Type 1 multiple master, PFB.
pub static FOXIT_SERIF_MM_FONT_DATA: [u8; 113417] =
    *include_bytes!("../data/fonts/FoxitSerifMM.pfb");
/// `kFoxitSansMMFontData`: the generic sans serif font. Type 1 multiple master, PFB.
pub static FOXIT_SANS_MM_FONT_DATA: [u8; 66919] = *include_bytes!("../data/fonts/FoxitSansMM.pfb");

/// `CFX_StandardFont::kNumStandardFonts`.
pub const NUM_STANDARD_FONTS: usize = 14;

/// `kFoxitFonts`: the fonts for the standard 14 fonts, in the order of
/// `CFX_StandardFont::Index`: Courier, Courier-Bold, Courier-BoldOblique,
/// Courier-Oblique, Helvetica, Helvetica-Bold, Helvetica-BoldOblique,
/// Helvetica-Oblique, Times-Roman, Times-Bold, Times-BoldItalic,
/// Times-Italic, Symbol, ZapfDingbats.
pub static FOXIT_FONTS: [&[u8]; NUM_STANDARD_FONTS] = [
    &FOXIT_FIXED_FONT_DATA,
    &FOXIT_FIXED_BOLD_FONT_DATA,
    &FOXIT_FIXED_BOLD_ITALIC_FONT_DATA,
    &FOXIT_FIXED_ITALIC_FONT_DATA,
    &FOXIT_SANS_FONT_DATA,
    &FOXIT_SANS_BOLD_FONT_DATA,
    &FOXIT_SANS_BOLD_ITALIC_FONT_DATA,
    &FOXIT_SANS_ITALIC_FONT_DATA,
    &FOXIT_SERIF_FONT_DATA,
    &FOXIT_SERIF_BOLD_FONT_DATA,
    &FOXIT_SERIF_BOLD_ITALIC_FONT_DATA,
    &FOXIT_SERIF_ITALIC_FONT_DATA,
    &FOXIT_SYMBOL_FONT_DATA,
    &FOXIT_DINGBATS_FONT_DATA,
];

/// `CFX_StandardFont::GetFontData` (`CFX_FontMgr::GetStandardFont` in
/// older PDFium): the font file for the standard font with the given value
/// of `CFX_StandardFont::Index`, `None` if the index is not below
/// [`NUM_STANDARD_FONTS`].
pub fn standard_font_data(index: usize) -> Option<&'static [u8]> {
    FOXIT_FONTS.get(index).copied()
}

/// `CFX_StandardFont::GetGenericSansFontData`: the multiple master font
/// PDFium substitutes for a sans serif font it does not have.
pub fn generic_sans_font_data() -> &'static [u8] {
    &FOXIT_SANS_MM_FONT_DATA
}

/// `CFX_StandardFont::GetGenericSerifFontData`: the multiple master font
/// PDFium substitutes for a serif font it does not have.
pub fn generic_serif_font_data() -> &'static [u8] {
    &FOXIT_SERIF_MM_FONT_DATA
}
