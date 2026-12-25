// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_fontencoding.cpp,
// cpdf_fontencoding.h, constants/font_encodings.h

//! The predefined encodings of simple fonts.
//!
//! Three types of PDFium are called `FontEncoding`, and two of them meet
//! here. The enum in the global namespace keeps the name, [`FontEncoding`];
//! the class `CPDF_FontEncoding` is [`PdfFontEncoding`]; `fxge::FontEncoding`,
//! the encoding of a character map of a font file, is that of the `fxge`
//! crate.

use fontdata::fxft_adobe_name_from_unicode;
use fxge::FontEncoding as CharMapEncoding;
use parser::decode::PDF_DOC_ENCODING;
use parser::{Array, Dictionary, Name, Number, Object};

use crate::font_encoding_tables::{
    ADOBE_SYMBOL_ENCODING, ADOBE_SYMBOL_ENCODING_NAMES, ADOBE_WIN_ANSI_ENCODING,
    ADOBE_WIN_ANSI_ENCODING_NAMES, MAC_EXPERT_ENCODING, MAC_EXPERT_ENCODING_NAMES,
    MAC_ROMAN_ENCODING, MAC_ROMAN_ENCODING_NAMES, MS_SYMBOL_ENCODING, PDF_DOC_ENCODING_NAMES,
    STANDARD_ENCODING, STANDARD_ENCODING_NAMES, ZAPF_ENCODING, ZAPF_ENCODING_NAMES,
};

/// The names an `/Encoding` can have: ISO 32000-1:2008 spec, table D1.
/// `pdfium::font_encodings`.
pub mod names {
    /// `kMacRomanEncoding`
    pub const MAC_ROMAN_ENCODING: &str = "MacRomanEncoding";
    /// `kWinAnsiEncoding`
    pub const WIN_ANSI_ENCODING: &str = "WinAnsiEncoding";
    /// `kPDFDocEncoding`
    pub const PDF_DOC_ENCODING: &str = "PDFDocEncoding";
    /// `kMacExpertEncoding`
    pub const MAC_EXPERT_ENCODING: &str = "MacExpertEncoding";
}

/// `kEncodingTableFirstChar`
const ENCODING_TABLE_FIRST_CHAR: u8 = 32;
/// `kPDFDocEncodingTableFirstChar`
const PDF_DOC_ENCODING_TABLE_FIRST_CHAR: u8 = 24;

/// `FontEncoding`: a predefined encoding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FontEncoding {
    /// `kBuiltin`: the one the font file has.
    #[default]
    Builtin,
    WinAnsi,
    MacRoman,
    MacExpert,
    Standard,
    AdobeSymbol,
    ZapfDingbats,
    PdfDoc,
    MsSymbol,
}

/// `PDF_FindCode`: the first code with the given Unicode value, zero if
/// there is none.
fn pdf_find_code(codes: &[u16; 256], unicode: u32) -> u32 {
    // The value is passed as `uint16_t`, which cuts it off.
    let unicode = unicode as u16;
    codes
        .iter()
        .position(|&code| code == unicode)
        .map_or(0, |i| i as u32)
}

/// `CharCodeFromUnicodeForEncoding`: the code of a character in the encoding
/// of a character map, zero if it has none.
pub fn char_code_from_unicode_for_encoding(encoding: CharMapEncoding, unicode: u32) -> u32 {
    match encoding {
        CharMapEncoding::Unicode => unicode,
        CharMapEncoding::AdobeStandard => pdf_find_code(&STANDARD_ENCODING, unicode),
        CharMapEncoding::AdobeExpert => pdf_find_code(&MAC_EXPERT_ENCODING, unicode),
        CharMapEncoding::Latin1 => pdf_find_code(&ADOBE_WIN_ANSI_ENCODING, unicode),
        CharMapEncoding::AppleRoman => pdf_find_code(&MAC_ROMAN_ENCODING, unicode),
        CharMapEncoding::AdobeCustom => pdf_find_code(&PDF_DOC_ENCODING, unicode),
        CharMapEncoding::Symbol => pdf_find_code(&MS_SYMBOL_ENCODING, unicode),
        CharMapEncoding::Big5
        | CharMapEncoding::Gb2312
        | CharMapEncoding::Johab
        | CharMapEncoding::None
        | CharMapEncoding::OldLatin2
        | CharMapEncoding::Sjis
        | CharMapEncoding::Wansung => 0,
    }
}

/// `UnicodeFromAppleRomanCharCode`
pub fn unicode_from_apple_roman_char_code(charcode: u8) -> u32 {
    MAC_ROMAN_ENCODING[charcode as usize] as u32
}

/// `UnicodesForPredefinedCharSet`: the Unicode value of each of the 256
/// codes of an encoding, zero where there is none. `None` for
/// [`FontEncoding::Builtin`].
pub fn unicodes_for_predefined_char_set(encoding: FontEncoding) -> Option<&'static [u16; 256]> {
    match encoding {
        FontEncoding::Builtin => None,
        FontEncoding::WinAnsi => Some(&ADOBE_WIN_ANSI_ENCODING),
        FontEncoding::MacRoman => Some(&MAC_ROMAN_ENCODING),
        FontEncoding::MacExpert => Some(&MAC_EXPERT_ENCODING),
        FontEncoding::Standard => Some(&STANDARD_ENCODING),
        FontEncoding::AdobeSymbol => Some(&ADOBE_SYMBOL_ENCODING),
        FontEncoding::ZapfDingbats => Some(&ZAPF_ENCODING),
        FontEncoding::PdfDoc => Some(&PDF_DOC_ENCODING),
        FontEncoding::MsSymbol => Some(&MS_SYMBOL_ENCODING),
    }
}

/// `CharNameFromPredefinedCharSet`: the glyph name of a character code.
/// There are none for [`FontEncoding::Builtin`] and
/// [`FontEncoding::MsSymbol`].
pub fn char_name_from_predefined_char_set(
    encoding: FontEncoding,
    charcode: u8,
) -> Option<&'static str> {
    let (first_char, names): (u8, &[&'static str]) = match encoding {
        FontEncoding::WinAnsi => (ENCODING_TABLE_FIRST_CHAR, &ADOBE_WIN_ANSI_ENCODING_NAMES),
        FontEncoding::MacRoman => (ENCODING_TABLE_FIRST_CHAR, &MAC_ROMAN_ENCODING_NAMES),
        FontEncoding::MacExpert => (ENCODING_TABLE_FIRST_CHAR, &MAC_EXPERT_ENCODING_NAMES),
        FontEncoding::Standard => (ENCODING_TABLE_FIRST_CHAR, &STANDARD_ENCODING_NAMES),
        FontEncoding::AdobeSymbol => (ENCODING_TABLE_FIRST_CHAR, &ADOBE_SYMBOL_ENCODING_NAMES),
        FontEncoding::ZapfDingbats => (ENCODING_TABLE_FIRST_CHAR, &ZAPF_ENCODING_NAMES),
        FontEncoding::PdfDoc => (PDF_DOC_ENCODING_TABLE_FIRST_CHAR, &PDF_DOC_ENCODING_NAMES),
        FontEncoding::Builtin | FontEncoding::MsSymbol => return None,
    };
    let index = charcode.checked_sub(first_char)?;
    names
        .get(index as usize)
        .copied()
        .filter(|name| !name.is_empty())
}

/// `CPDF_FontEncoding`: the Unicode value of each character code of a simple
/// font. It starts as a predefined encoding and is then changed code by code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PdfFontEncoding {
    unicodes: [u32; Self::ENCODING_TABLE_SIZE],
}

impl PdfFontEncoding {
    /// `kEncodingTableSize`
    pub const ENCODING_TABLE_SIZE: usize = 256;

    /// `CPDF_FontEncoding(FontEncoding predefined_encoding)`. All values are
    /// zero for [`FontEncoding::Builtin`].
    pub fn new(predefined_encoding: FontEncoding) -> Self {
        PdfFontEncoding {
            unicodes: unicodes_for_predefined_char_set(predefined_encoding)
                .map_or([0; Self::ENCODING_TABLE_SIZE], |src| src.map(u32::from)),
        }
    }

    /// `CPDF_FontEncoding::IsIdentical`
    pub fn is_identical(&self, another: &PdfFontEncoding) -> bool {
        self == another
    }

    /// `CPDF_FontEncoding::UnicodeFromCharCode`
    pub fn unicode_from_char_code(&self, charcode: u8) -> u32 {
        self.unicodes[charcode as usize]
    }

    /// `CPDF_FontEncoding::CharCodeFromUnicode`: the first code with the
    /// given value.
    pub fn char_code_from_unicode(&self, unicode: u32) -> Option<u32> {
        // `wchar_t` is signed: C++ turns larger values down.
        if unicode > i32::MAX as u32 {
            return None;
        }
        self.unicodes
            .iter()
            .position(|&value| value == unicode)
            .map(|i| i as u32)
    }

    /// `CPDF_FontEncoding::SetUnicode`
    pub fn set_unicode(&mut self, charcode: u8, unicode: u32) {
        self.unicodes[charcode as usize] = unicode;
    }

    /// `CPDF_FontEncoding::Realize`: the value of an `/Encoding` entry that
    /// stands for this encoding. `None` if it is the standard encoding or
    /// that of the Symbol font, which have no name there.
    pub fn realize(&self) -> Option<Object> {
        const ENCODINGS: [(FontEncoding, Option<&str>); 5] = [
            (FontEncoding::WinAnsi, Some(names::WIN_ANSI_ENCODING)),
            (FontEncoding::MacRoman, Some(names::MAC_ROMAN_ENCODING)),
            (FontEncoding::MacExpert, Some(names::MAC_EXPERT_ENCODING)),
            (FontEncoding::Standard, None),
            (FontEncoding::AdobeSymbol, None),
        ];

        let predefined = ENCODINGS
            .iter()
            .find(|&&(encoding, _)| *self == PdfFontEncoding::new(encoding));
        if let Some((_, name)) = predefined {
            return name.map(|name| Name::new(name).into());
        }

        let diff = Array::new();
        for (i, (&unicode, &standard)) in self
            .unicodes
            .iter()
            .zip(&ADOBE_WIN_ANSI_ENCODING)
            .enumerate()
        {
            if standard as u32 == unicode {
                continue;
            }
            diff.append(Number::new_int(i as i32));
            // `AdobeNameFromUnicode`
            diff.append(Name::new(fxft_adobe_name_from_unicode(unicode)));
        }

        let dict = Dictionary::new();
        dict.set_for("BaseEncoding", Name::new(names::WIN_ANSI_ENCODING));
        dict.set_for("Differences", diff);
        Some(dict.into())
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file; the tables and functions are
    // compared with the C++ in tests/cxx_reference.rs.

    use super::*;

    #[test]
    fn char_names() {
        use FontEncoding::*;
        for (encoding, charcode, name) in [
            (WinAnsi, 0x41, Some("A")),
            (WinAnsi, 0x80, Some("Euro")),
            (WinAnsi, 0x1f, None),
            (MacRoman, 0x80, Some("Adieresis")),
            (MacExpert, 0x21, Some("exclamsmall")),
            (Standard, 0x27, Some("quoteright")),
            (AdobeSymbol, 0x61, Some("alpha")),
            (ZapfDingbats, 0x21, Some("a1")),
            (ZapfDingbats, 0xff, None),
            (PdfDoc, 0x17, None),
            (PdfDoc, 0x18, Some("breve")),
            (PdfDoc, 0xff, Some("ydieresis")),
            (Builtin, 0x41, None),
            (MsSymbol, 0x41, None),
        ] {
            assert_eq!(
                char_name_from_predefined_char_set(encoding, charcode),
                name,
                "{encoding:?} {charcode:#x}"
            );
        }
    }

    #[test]
    fn code_from_unicode() {
        use CharMapEncoding::*;
        for (encoding, unicode, code) in [
            (Unicode, 0x12345, 0x12345),
            (Latin1, 0x20ac, 0x80),
            (AppleRoman, 0xc4, 0x80),
            (AdobeStandard, 0x2019, 0x27),
            (AdobeCustom, 0x2d8, 0x18),
            (Symbol, 0x3b1, 0x61),
            // Cut off to 16 bits.
            (Latin1, 0x10041, 0x41),
            (Latin1, 0x4e00, 0),
            (Gb2312, 0x41, 0),
        ] {
            assert_eq!(
                char_code_from_unicode_for_encoding(encoding, unicode),
                code,
                "{encoding:?} {unicode:#x}"
            );
        }
        assert_eq!(unicode_from_apple_roman_char_code(0x80), 0xc4);
    }

    #[test]
    fn font_encoding() {
        let mut encoding = PdfFontEncoding::new(FontEncoding::WinAnsi);
        assert!(encoding.is_identical(&PdfFontEncoding::new(FontEncoding::WinAnsi)));
        assert_eq!(encoding.unicode_from_char_code(0x80), 0x20ac);
        assert_eq!(encoding.char_code_from_unicode(0x20ac), Some(0x80));
        assert_eq!(encoding.char_code_from_unicode(0x4e00), None);
        assert_eq!(encoding.char_code_from_unicode(u32::MAX), None);
        encoding.set_unicode(0x80, 0x4e00);
        assert_eq!(encoding.char_code_from_unicode(0x4e00), Some(0x80));
        assert!(!encoding.is_identical(&PdfFontEncoding::new(FontEncoding::WinAnsi)));

        let builtin = PdfFontEncoding::new(FontEncoding::Builtin);
        assert_eq!(builtin.unicode_from_char_code(0x41), 0);
        assert_eq!(builtin.char_code_from_unicode(0), Some(0));
    }

    #[test]
    fn realize() {
        for (encoding, name) in [
            (FontEncoding::WinAnsi, Some("WinAnsiEncoding")),
            (FontEncoding::MacRoman, Some("MacRomanEncoding")),
            (FontEncoding::MacExpert, Some("MacExpertEncoding")),
            (FontEncoding::Standard, None),
            (FontEncoding::AdobeSymbol, None),
        ] {
            let object = PdfFontEncoding::new(encoding).realize();
            assert_eq!(object.is_some(), name.is_some(), "{encoding:?}");
            if let (Some(object), Some(name)) = (object, name) {
                assert!(object.is_name());
                assert_eq!(object.get_string(), name);
            }
        }

        let mut encoding = PdfFontEncoding::new(FontEncoding::WinAnsi);
        encoding.set_unicode(0x41, 0x3b1);
        let object = encoding.realize().unwrap();
        let dict = object.as_dictionary().unwrap();
        assert_eq!(dict.get_name_for("BaseEncoding"), "WinAnsiEncoding");
        let diff = dict.get_array_for("Differences").unwrap();
        assert_eq!(diff.size(), 2);
        assert_eq!(diff.get_integer_at(0), 0x41);
        assert_eq!(diff.get_byte_string_at(1), "alpha");
    }
}
