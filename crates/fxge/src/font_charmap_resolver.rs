// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/cfx_charmap_resolver.cpp, cfx_charmap_resolver.h

//! From characters to glyphs.

use crate::font::Font;
use crate::font_util::FontEncoding;

/// `CFX_CharmapResolver`, as `CreateUnicode` makes it.
#[derive(Clone, Copy)]
pub struct CharmapResolver<'a> {
    font: &'a Font,
}

impl<'a> CharmapResolver<'a> {
    /// `CreateUnicode`
    pub fn create_unicode(font: &'a Font) -> Self {
        Self { font }
    }

    /// `GlyphFromCharCode`
    pub fn glyph_from_char_code(&self, charcode: u32) -> u32 {
        let Some(face) = self.font.get_face() else {
            return charcode;
        };
        if face.select_char_map(FontEncoding::Unicode) {
            return face.get_char_index(charcode);
        }
        if self
            .font
            .get_subst_font()
            .is_some_and(|subst_font| subst_font.is_symbolic())
        {
            let mut index = 0;
            if face.select_char_map(FontEncoding::Symbol) {
                index = face.get_char_index(charcode);
            }
            if index == 0 && face.select_char_map(FontEncoding::AppleRoman) {
                return face.get_char_index(charcode);
            }
        }
        charcode
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font_standard::StandardFont;

    #[test]
    fn without_a_face() {
        let font = Font::new();
        assert_eq!(
            65,
            CharmapResolver::create_unicode(&font).glyph_from_char_code(65)
        );
    }

    #[test]
    fn unicode_charmap() {
        let mut font = Font::new();
        assert!(font.load_face_zero_from_span(StandardFont::Helvetica.get_font_data(), false, 0));
        let resolver = CharmapResolver::create_unicode(&font);
        let face = font.get_face().unwrap();
        assert_eq!(face.get_name_index(b"A"), resolver.glyph_from_char_code(65));
        assert_eq!(0, resolver.glyph_from_char_code(0x4E00));
    }
}
