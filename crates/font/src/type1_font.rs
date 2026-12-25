// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_type1font.cpp, cpdf_type1font.h

//! Type 1 fonts, the 14 standard ones among them.
//!
//! What PDFium does on macOS only (a second table of glyphs, for Core Text)
//! is left out.

use std::rc::Rc;

use fxge::Face;
use fxge::font_standard::StandardFont;
use fxge::font_util::{
    FONT_STYLE_NON_SYMBOLIC, FONT_STYLE_SYMBOLIC, font_style_is_non_symbolic,
    font_style_is_symbolic, unicode_from_adobe_name,
};

use crate::face_based_simple_font::FaceBasedSimpleFont;
use crate::font::{
    FontBase, FontImpl, WINDOWS_SYMBOL_CHAR_MAP, get_adobe_char_name, use_tt_charmap,
};
use crate::font_encoding::{FontEncoding, PdfFontEncoding};
use crate::simple_font::{NOT_DEF, SPACE, SimpleFont};

/// `UseType1Charmap`
fn use_type1_charmap(face: &Face) -> bool {
    let num_charmaps = face.get_char_map_count();
    if num_charmaps == 0 {
        return false;
    }

    let is_first_charmap_unicode =
        face.get_char_map_encoding_by_index(0) == fxge::FontEncoding::Unicode;
    if num_charmaps == 1 && is_first_charmap_unicode {
        return false;
    }

    face.set_char_map_by_index(is_first_charmap_unicode.into());
    true
}

/// `CPDF_Type1Font`
pub struct Type1Font {
    font: FaceBasedSimpleFont,
    base14_font: Option<StandardFont>,
}

impl Type1Font {
    /// `CPDF_Type1Font::Load`
    pub(crate) fn load(base: FontBase) -> Self {
        let base14_font = StandardFont::get_standard_font_index(base.base_font_name.as_bytes());
        let mut font = FaceBasedSimpleFont::new(base, false);
        if let Some(base14_font) = base14_font {
            let base = &mut font.simple.base;
            base.base_font_name = base14_font.get_canonical_font_name();

            let font_desc = base.font_dict.get_dict_for("FontDescriptor");
            base.flags = if let Some(font_desc) = font_desc
                && font_desc.key_exist("Flags")
            {
                font_desc.get_integer_for("Flags") as u32
            } else if base14_font.is_symbolic_font() {
                FONT_STYLE_SYMBOLIC
            } else {
                FONT_STYLE_NON_SYMBOLIC
            };
            if base14_font == StandardFont::Symbol {
                font.simple.base_encoding = FontEncoding::AdobeSymbol;
            } else if base14_font == StandardFont::Dingbats {
                font.simple.base_encoding = FontEncoding::ZapfDingbats;
            } else if font_style_is_non_symbolic(base.flags) {
                font.simple.base_encoding = FontEncoding::Standard;
            }
            if base14_font.is_fixed_font() {
                font.fill_char_widths(600);
            }
        }
        // `IsSymbolicFont`
        let is_symbolic_font = base14_font.is_some_and(StandardFont::is_symbolic_font);
        font.load_common(|font| load_glyph_map(font, is_symbolic_font));
        Type1Font { font, base14_font }
    }

    pub(crate) fn imp(&self) -> &dyn FontImpl {
        &self.font
    }

    /// `IsBase14Font`: whether the name is that of a standard font.
    pub fn is_base14_font(&self) -> bool {
        self.base14_font.is_some()
    }

    /// `GetEncoding`
    pub fn get_encoding(&self) -> &PdfFontEncoding {
        &self.font.simple.encoding
    }
}

/// `CPDF_Type1Font::LoadGlyphMap`
fn load_glyph_map(font: &mut FaceBasedSimpleFont, is_symbolic_font: bool) {
    let Some(face) = font.simple.base.font.get_face().map(Rc::clone) else {
        return;
    };
    let face = &*face;

    let FaceBasedSimpleFont {
        simple:
            SimpleFont {
                base,
                encoding,
                base_encoding,
                char_names,
            },
        glyph_index,
        ..
    } = font;

    if base.font_file.is_none() && !is_symbolic_font && base.font.is_tt_font() {
        if use_tt_charmap(face, WINDOWS_SYMBOL_CHAR_MAP) {
            let mut got_one = false;
            for charcode in 0..=255_u8 {
                /// `prefix`
                const PREFIX: [u8; 4] = [0x00, 0xf0, 0xf1, 0xf2];
                for prefix in PREFIX {
                    let unicode = u16::from_be_bytes([prefix, charcode]);
                    let glyph = face.get_char_index(unicode.into());
                    glyph_index[usize::from(charcode)] = glyph;
                    if glyph != 0 {
                        got_one = true;
                        break;
                    }
                }
            }
            if got_one {
                return;
            }
        }
        face.select_char_map(fxge::FontEncoding::Unicode);
        if *base_encoding == FontEncoding::Builtin {
            *base_encoding = FontEncoding::Standard;
        }

        for charcode in 0..=255_u8 {
            let Some(name) = get_adobe_char_name(*base_encoding, char_names, charcode.into())
            else {
                continue;
            };

            let glyph_index = &mut glyph_index[usize::from(charcode)];
            encoding.set_unicode(charcode, unicode_from_adobe_name(name));
            *glyph_index = face.get_char_index(encoding.unicode_from_char_code(charcode));
            if *glyph_index == 0 && name == NOT_DEF {
                encoding.set_unicode(charcode, 0x20);
                *glyph_index = face.get_char_index(0x20);
            }
        }
        return;
    }
    use_type1_charmap(face);
    if font_style_is_symbolic(base.flags) {
        for charcode in 0..=255_u8 {
            let glyph_index = &mut glyph_index[usize::from(charcode)];
            if let Some(name) = get_adobe_char_name(*base_encoding, char_names, charcode.into()) {
                encoding.set_unicode(charcode, unicode_from_adobe_name(name));
                *glyph_index = base.font.get_name_index(name);
            } else {
                *glyph_index = face.get_char_index(charcode.into());
                if *glyph_index != 0 {
                    // The value is zero if there is no name.
                    let glyph_name = face.get_glyph_name(*glyph_index);
                    encoding.set_unicode(charcode, unicode_from_adobe_name(glyph_name.as_bytes()));
                }
            }
        }
        return;
    }

    let has_unicode = face.select_char_map(fxge::FontEncoding::Unicode);
    for charcode in 0..=255_u8 {
        let Some(name) = get_adobe_char_name(*base_encoding, char_names, charcode.into()) else {
            continue;
        };

        let glyph_index = &mut glyph_index[usize::from(charcode)];
        encoding.set_unicode(charcode, unicode_from_adobe_name(name));
        *glyph_index = base.font.get_name_index(name);
        if *glyph_index != 0 {
            continue;
        }

        if name != NOT_DEF && name != SPACE {
            *glyph_index = face.get_char_index(if has_unicode {
                encoding.unicode_from_char_code(charcode)
            } else {
                charcode.into()
            });
        } else {
            encoding.set_unicode(charcode, 0x20);
            *glyph_index = Face::INVALID_GLYPH_INDEX;
        }
    }
}
