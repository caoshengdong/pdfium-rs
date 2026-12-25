// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_simplefont.cpp,
// cpdf_simplefont.h

//! 8-bit fonts, supporting at most 256 characters mapped via `/Encoding`.
//! See ISO 32000-1:2008, section 9.6.

use fxcrt::ByteString;
use fxge::font_util::font_style_is_symbolic;
use parser::{Dictionary, Object};

use crate::font::FontBase;
use crate::font_encoding::{FontEncoding, PdfFontEncoding, names};

/// `kInternalTableSize`
pub(crate) const INTERNAL_TABLE_SIZE: usize = 256;

/// `kNotDef`
pub(crate) const NOT_DEF: &[u8] = b".notdef";
/// `kSpace`
pub(crate) const SPACE: &[u8] = b"space";

/// `GetPredefinedEncoding`
fn get_predefined_encoding(value: &ByteString) -> Option<FontEncoding> {
    if *value == names::WIN_ANSI_ENCODING {
        Some(FontEncoding::WinAnsi)
    } else if *value == names::MAC_ROMAN_ENCODING {
        Some(FontEncoding::MacRoman)
    } else if *value == names::MAC_EXPERT_ENCODING {
        Some(FontEncoding::MacExpert)
    } else if *value == names::PDF_DOC_ENCODING {
        Some(FontEncoding::PdfDoc)
    } else {
        None
    }
}

/// `CPDF_SimpleFont`: what Type 1, TrueType and Type 3 fonts have in common.
pub(crate) struct SimpleFont {
    pub(crate) base: FontBase,
    pub(crate) encoding: PdfFontEncoding,
    pub(crate) base_encoding: FontEncoding,
    /// `char_names_`: empty, or 256 names, some of them empty.
    pub(crate) char_names: Vec<ByteString>,
}

impl SimpleFont {
    pub(crate) fn new(base: FontBase) -> Self {
        SimpleFont {
            base,
            encoding: PdfFontEncoding::new(FontEncoding::Builtin),
            base_encoding: FontEncoding::Builtin,
            char_names: Vec::new(),
        }
    }

    /// `CPDF_SimpleFont::LoadDifferences`
    fn load_differences(&mut self, encoding: &Dictionary) {
        let Some(diffs) = encoding.get_array_for("Differences") else {
            return;
        };

        self.char_names
            .resize(INTERNAL_TABLE_SIZE, ByteString::new());
        let mut cur_code = 0_u32;
        for i in 0..diffs.size() {
            match diffs.get_direct_object_at(i) {
                None => {}
                Some(Object::Name(name)) => {
                    if let Some(char_name) = self.char_names.get_mut(cur_code as usize) {
                        *char_name = name.get_string();
                    }
                    cur_code = cur_code.wrapping_add(1);
                }
                // A negative number is a large one.
                Some(element) => cur_code = element.get_integer() as u32,
            }
        }
    }

    /// `CPDF_SimpleFont::LoadPDFEncoding`
    pub(crate) fn load_pdf_encoding(&mut self, embedded: bool, true_type: bool) {
        let Some(encoding) = self.base.font_dict.get_direct_object_for("Encoding") else {
            if self.base.base_font_name == "Symbol" {
                self.base_encoding = if true_type {
                    FontEncoding::MsSymbol
                } else {
                    FontEncoding::AdobeSymbol
                };
            } else if !embedded && self.base_encoding == FontEncoding::Builtin {
                self.base_encoding = FontEncoding::WinAnsi;
            }
            return;
        };

        let has_own_encoding = matches!(
            self.base_encoding,
            FontEncoding::AdobeSymbol | FontEncoding::ZapfDingbats
        );
        if encoding.is_name() {
            if has_own_encoding {
                return;
            }
            if font_style_is_symbolic(self.base.flags) && self.base.base_font_name == "Symbol" {
                if !true_type {
                    self.base_encoding = FontEncoding::AdobeSymbol;
                }
                return;
            }
            let mut name = encoding.get_string();
            if name == names::MAC_EXPERT_ENCODING {
                name = names::WIN_ANSI_ENCODING.into();
            }
            if let Some(encoding) = get_predefined_encoding(&name) {
                self.base_encoding = encoding;
            }
            return;
        }

        let Some(dict) = encoding.as_dictionary() else {
            return;
        };

        if !has_own_encoding {
            let mut name = dict.get_byte_string_for("BaseEncoding");
            if true_type && name == names::MAC_EXPERT_ENCODING {
                name = names::WIN_ANSI_ENCODING.into();
            }
            if let Some(encoding) = get_predefined_encoding(&name) {
                self.base_encoding = encoding;
            }
        }
        if (!embedded || true_type) && self.base_encoding == FontEncoding::Builtin {
            self.base_encoding = FontEncoding::Standard;
        }

        self.load_differences(dict);
    }

    /// `CPDF_SimpleFont::IsUnicodeCompatible`
    pub(crate) fn is_unicode_compatible(&self) -> bool {
        !matches!(
            self.base_encoding,
            FontEncoding::Builtin | FontEncoding::AdobeSymbol | FontEncoding::ZapfDingbats
        )
    }

    /// `CPDF_SimpleFont::UnicodeFromCharCode`
    pub(crate) fn unicode_from_char_code(&self, charcode: u32) -> Vec<u32> {
        unicode_from_char_code(&self.base, &self.encoding, charcode)
    }

    /// `CPDF_SimpleFont::CharCodeFromUnicode`
    pub(crate) fn char_code_from_unicode(&self, unicode: u32) -> Option<u32> {
        self.base
            .char_code_from_unicode(unicode)
            .or_else(|| self.encoding.char_code_from_unicode(unicode))
    }
}

/// `CPDF_SimpleFont::UnicodeFromCharCode`, while the encoding is being made.
pub(crate) fn unicode_from_char_code(
    base: &FontBase,
    encoding: &PdfFontEncoding,
    charcode: u32,
) -> Vec<u32> {
    let unicode = base.unicode_from_char_code(charcode);
    if !unicode.is_empty() {
        return unicode;
    }
    match encoding.unicode_from_char_code(charcode as u8) {
        0 => Vec::new(),
        unicode => vec![unicode],
    }
}

// The test of cpdf_simplefont_unittest.cpp is about
// `CPDF_FaceBasedSimpleFont` and is in that module.
