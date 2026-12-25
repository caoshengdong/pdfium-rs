// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_truetypefont.cpp,
// cpdf_truetypefont.h

//! TrueType fonts.

use std::rc::Rc;

use fxge::Face;
use fxge::font_util::{
    font_style_is_non_symbolic, font_style_is_symbolic, unicode_from_adobe_name,
};

use crate::face_based_simple_font::FaceBasedSimpleFont;
use crate::font::{
    FontBase, FontImpl, MAC_ROMAN_CHAR_MAP, WINDOWS_SYMBOL_CHAR_MAP, get_adobe_char_name,
    use_tt_charmap, use_tt_charmap_unicode,
};
use crate::font_encoding::{
    FontEncoding, PdfFontEncoding, char_code_from_unicode_for_encoding,
    unicode_from_apple_roman_char_code, unicodes_for_predefined_char_set,
};
use crate::simple_font::{NOT_DEF, SimpleFont, unicode_from_char_code};

/// `kPlatformAppleUnicode`
const PLATFORM_APPLE_UNICODE: u16 = 0;
/// `kPlatformMac`
const PLATFORM_MAC: u16 = 1;
/// `kPlatformWindows`
const PLATFORM_WINDOWS: u16 = 3;

/// `GetGlyphIndexForMSSymbol`
fn get_glyph_index_for_ms_symbol(face: &Face, charcode: u8) -> u32 {
    /// `kPrefix`
    const PREFIX: [u8; 4] = [0x00, 0xF0, 0xF1, 0xF2];
    PREFIX
        .into_iter()
        .map(|c| face.get_char_index(u16::from_be_bytes([c, charcode]).into()))
        .find(|&val| val != 0)
        .unwrap_or(0)
}

/// `IsWinAnsiOrMacRomanEncoding`
fn is_win_ansi_or_mac_roman_encoding(encoding: FontEncoding) -> bool {
    matches!(encoding, FontEncoding::WinAnsi | FontEncoding::MacRoman)
}

/// `CPDF_TrueTypeFont::CharmapType`
#[derive(Clone, Copy, PartialEq, Eq)]
enum CharmapType {
    MsUnicode,
    MsSymbol,
    MacRoman,
    Other,
}

/// `CPDF_TrueTypeFont`
pub struct TrueTypeFont {
    font: FaceBasedSimpleFont,
}

impl TrueTypeFont {
    /// `CPDF_TrueTypeFont::Load`
    pub(crate) fn load(base: FontBase) -> Self {
        let mut font = FaceBasedSimpleFont::new(base, true);
        font.load_common(load_glyph_map);
        TrueTypeFont { font }
    }

    pub(crate) fn imp(&self) -> &dyn FontImpl {
        &self.font
    }

    /// `GetEncoding`
    pub fn get_encoding(&self) -> &PdfFontEncoding {
        &self.font.simple.encoding
    }
}

/// `CPDF_TrueTypeFont::LoadGlyphMap`
fn load_glyph_map(font: &mut FaceBasedSimpleFont) {
    let Some(face) = font.simple.base.font.get_face().map(Rc::clone) else {
        return;
    };
    let face = &*face;

    let base_encoding = determine_encoding(&font.simple, face);
    let FaceBasedSimpleFont {
        simple:
            SimpleFont {
                base,
                encoding,
                char_names,
                ..
            },
        glyph_index,
        ..
    } = font;
    if (is_win_ansi_or_mac_roman_encoding(base_encoding) && char_names.is_empty())
        || font_style_is_non_symbolic(base.flags)
    {
        if face.has_glyph_names() && face.get_char_map_count() == 0 {
            set_glyph_indices_from_first_char(base, glyph_index);
            return;
        }

        let charmap_type = determine_charmap_type(face, base.flags);
        let to_unicode = base.font_dict.key_exist("ToUnicode");
        for charcode in 0..=255_u8 {
            let glyph_index = &mut glyph_index[usize::from(charcode)];
            let Some(name) = get_adobe_char_name(base_encoding, char_names, charcode.into()) else {
                *glyph_index = if base.font_file.is_some() {
                    face.get_char_index(charcode.into())
                } else {
                    Face::INVALID_GLYPH_INDEX
                };
                continue;
            };
            let unicode = unicode_from_adobe_name(name);
            encoding.set_unicode(charcode, unicode);
            if charmap_type == CharmapType::MsSymbol {
                *glyph_index = get_glyph_index_for_ms_symbol(face, charcode);
            } else if unicode != 0 {
                if charmap_type == CharmapType::MsUnicode {
                    *glyph_index = face.get_char_index(unicode);
                } else if charmap_type == CharmapType::MacRoman {
                    let maccode = char_code_from_unicode_for_encoding(
                        fxge::FontEncoding::AppleRoman,
                        unicode,
                    );
                    *glyph_index = if maccode == 0 {
                        face.get_name_index(name)
                    } else {
                        face.get_char_index(maccode)
                    };
                }
            }
            if *glyph_index != 0 && *glyph_index != Face::INVALID_GLYPH_INDEX {
                continue;
            }
            if name == NOT_DEF {
                *glyph_index = face.get_char_index(32);
                continue;
            }
            *glyph_index = face.get_name_index(name);
            if *glyph_index != 0 || !to_unicode {
                continue;
            }

            let unicode = unicode_from_char_code(base, encoding, charcode.into());
            if let Some(&front_char) = unicode.first() {
                *glyph_index = face.get_char_index(front_char);
                encoding.set_unicode(charcode, front_char);
            }
        }
        return;
    }
    if use_tt_charmap(face, WINDOWS_SYMBOL_CHAR_MAP) {
        for charcode in 0..=255_u8 {
            glyph_index[usize::from(charcode)] = get_glyph_index_for_ms_symbol(face, charcode);
        }
        if has_any_glyph_index(glyph_index) {
            if base_encoding != FontEncoding::Builtin {
                for charcode in 0..=255_u8 {
                    if let Some(name) =
                        get_adobe_char_name(base_encoding, char_names, charcode.into())
                    {
                        encoding.set_unicode(charcode, unicode_from_adobe_name(name));
                    }
                }
            } else if use_tt_charmap(face, MAC_ROMAN_CHAR_MAP) {
                for charcode in 0..=255_u8 {
                    encoding.set_unicode(charcode, unicode_from_apple_roman_char_code(charcode));
                }
            }
            return;
        }
    }
    if use_tt_charmap(face, MAC_ROMAN_CHAR_MAP) {
        for charcode in 0..=255_u8 {
            glyph_index[usize::from(charcode)] = face.get_char_index(charcode.into());
            encoding.set_unicode(charcode, unicode_from_apple_roman_char_code(charcode));
        }
        if base.font_file.is_some() || has_any_glyph_index(glyph_index) {
            return;
        }
    }
    if face.select_char_map(fxge::FontEncoding::Unicode) {
        let unicodes = unicodes_for_predefined_char_set(base_encoding);
        for charcode in 0..=255_u8 {
            if base.font_file.is_some() {
                encoding.set_unicode(charcode, charcode.into());
            } else if let Some(name) =
                get_adobe_char_name(FontEncoding::Builtin, char_names, charcode.into())
            {
                encoding.set_unicode(charcode, unicode_from_adobe_name(name));
            } else if let Some(unicodes) = unicodes {
                encoding.set_unicode(charcode, unicodes[usize::from(charcode)].into());
            }
            glyph_index[usize::from(charcode)] =
                face.get_char_index(encoding.unicode_from_char_code(charcode));
        }
        if has_any_glyph_index(glyph_index) {
            return;
        }
    }
    for (glyph_index, charcode) in glyph_index.iter_mut().zip(0..) {
        *glyph_index = charcode;
    }
}

/// `CPDF_TrueTypeFont::HasAnyGlyphIndex`
fn has_any_glyph_index(glyph_index: &[u32]) -> bool {
    glyph_index.iter().any(|&glyph_index| glyph_index != 0)
}

/// `CPDF_TrueTypeFont::DetermineCharmapType`: also selects the map.
fn determine_charmap_type(face: &Face, flags: u32) -> CharmapType {
    if use_tt_charmap_unicode(face) {
        return CharmapType::MsUnicode;
    }

    let mut types = [
        (MAC_ROMAN_CHAR_MAP, CharmapType::MacRoman),
        (WINDOWS_SYMBOL_CHAR_MAP, CharmapType::MsSymbol),
    ];
    if !font_style_is_non_symbolic(flags) {
        types.reverse();
    }
    types
        .into_iter()
        .find(|&(charmap, _)| use_tt_charmap(face, charmap))
        .map_or(CharmapType::Other, |(_, charmap_type)| charmap_type)
}

/// `CPDF_TrueTypeFont::DetermineEncoding`
fn determine_encoding(font: &SimpleFont, face: &Face) -> FontEncoding {
    let base_encoding = font.base_encoding;
    if font.base.font_file.is_none()
        || !font_style_is_symbolic(font.base.flags)
        || !is_win_ansi_or_mac_roman_encoding(base_encoding)
    {
        return base_encoding;
    }

    let num_charmaps = face.get_char_map_count();
    if num_charmaps == 0 {
        return base_encoding;
    }

    let supports = |platforms: &[u16]| {
        (0..num_charmaps).any(|i| platforms.contains(&face.get_char_map_platform_id_by_index(i)))
    };
    let support_win = supports(&[PLATFORM_APPLE_UNICODE, PLATFORM_WINDOWS]);
    let support_mac = supports(&[PLATFORM_MAC]);

    if base_encoding == FontEncoding::WinAnsi && !support_win {
        return if support_mac {
            FontEncoding::MacRoman
        } else {
            FontEncoding::Builtin
        };
    }
    if base_encoding == FontEncoding::MacRoman && !support_mac {
        return if support_win {
            FontEncoding::WinAnsi
        } else {
            FontEncoding::Builtin
        };
    }
    base_encoding
}

/// `CPDF_TrueTypeFont::SetGlyphIndicesFromFirstChar`
fn set_glyph_indices_from_first_char(base: &FontBase, glyph_index: &mut [u32]) {
    let start_char = base.font_dict.get_integer_for("FirstChar");
    if !(0..=255).contains(&start_char) {
        return;
    }

    let (zeroed_glyphs, set_glyphs) = glyph_index.split_at_mut(start_char as usize);
    zeroed_glyphs.fill(0);
    for (glyph_index, value) in set_glyphs.iter_mut().zip(3..) {
        *glyph_index = value;
    }
}

#[cfg(test)]
#[path = "true_type_font_tests.rs"]
mod tests;
