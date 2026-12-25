// Copyright 2026 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fpdfapi/font/cpdf_facebasedsimplefont.cpp,
// cpdf_facebasedsimplefont.h

//! Simple fonts backed by a font face (Type 1 and TrueType). Type 3 fonts
//! are the only simple fonts that are not.

use std::cell::Cell;

use fxcrt::Rect;
use fxcrt::codepage::CodePage;
use fxge::Face;
use fxge::font_util::{
    FONT_STYLE_FIXED_PITCH, FONT_WEIGHT_EXTRA_BOLD, FONT_WEIGHT_EXTRA_LIGHT, FONT_WEIGHT_NORMAL,
    font_style_is_all_caps, font_style_is_fixed_pitch, font_style_is_symbolic,
    maybe_remove_subsetted_font_prefix,
};
use parser::Dictionary;

use crate::font::{FontBase, FontImpl, check_font_metrics};
use crate::font_encoding::FontEncoding;
use crate::simple_font::{INTERNAL_TABLE_SIZE, SimpleFont};

/// The width of a character that is not known yet.
const NO_WIDTH: u16 = 0xffff;

/// `CPDF_FaceBasedSimpleFont`
pub(crate) struct FaceBasedSimpleFont {
    pub(crate) simple: SimpleFont,
    is_true_type: bool,
    /// `use_font_width_`: whether the widths are those of the font program.
    use_font_width: bool,
    pub(crate) glyph_index: [u32; INTERNAL_TABLE_SIZE],
    char_width: [Cell<u16>; INTERNAL_TABLE_SIZE],
    char_bbox: [Cell<Rect>; INTERNAL_TABLE_SIZE],
}

impl FaceBasedSimpleFont {
    pub(crate) fn new(base: FontBase, is_true_type: bool) -> Self {
        FaceBasedSimpleFont {
            simple: SimpleFont::new(base),
            is_true_type,
            use_font_width: false,
            glyph_index: [Face::INVALID_GLYPH_INDEX; INTERNAL_TABLE_SIZE],
            char_width: [const { Cell::new(NO_WIDTH) }; INTERNAL_TABLE_SIZE],
            char_bbox: [const { Cell::new(Rect::new(-1, -1, -1, -1)) }; INTERNAL_TABLE_SIZE],
        }
    }

    /// `std::ranges::fill(char_width_, ...)`
    pub(crate) fn fill_char_widths(&self, width: u16) {
        for char_width in &self.char_width {
            char_width.set(width);
        }
    }

    /// `CPDF_FaceBasedSimpleFont::LoadCharMetrics`
    fn load_char_metrics(&self, charcode: usize) {
        let base = &self.simple.base;
        let Some(face) = base.font.get_face() else {
            return;
        };
        let glyph_index = self.glyph_index[charcode];
        if glyph_index == Face::INVALID_GLYPH_INDEX {
            if base.font_file.is_none() && charcode != 32 {
                self.load_char_metrics(32);
                self.char_bbox[charcode].set(self.char_bbox[32].get());
                if self.use_font_width {
                    self.char_width[charcode].set(self.char_width[32].get());
                }
            }
            return;
        }

        let Some(glyph) = face.load_glyph(glyph_index) else {
            return;
        };

        let mut char_bbox = face.get_glyph_bbox(&glyph);
        if self.use_font_width {
            let tt_width = face.get_glyph_tt_width(&glyph);
            let char_width = self.char_width[charcode].get();
            if char_width == NO_WIDTH {
                self.char_width[charcode].set(tt_width as u16);
            } else if tt_width != 0 && !self.is_embedded() {
                let scale = |value: i32| {
                    value
                        .wrapping_mul(i32::from(char_width))
                        .wrapping_div(tt_width)
                };
                char_bbox.right = scale(char_bbox.right);
                char_bbox.left = scale(char_bbox.left);
            }
        }
        self.char_bbox[charcode].set(char_bbox);
    }

    /// `CPDF_FaceBasedSimpleFont::LoadCharWidths`
    fn load_char_widths(&mut self, font_desc: Option<&Dictionary>) {
        let font_dict = &self.simple.base.font_dict;
        let width_array = font_dict.get_array_for("Widths");
        self.use_font_width = width_array.is_none();
        let Some(width_array) = width_array else {
            return;
        };

        if let Some(font_desc) = font_desc
            && font_desc.key_exist("MissingWidth")
        {
            self.fill_char_widths(font_desc.get_integer_for("MissingWidth") as u16);
        }

        // Negative numbers become large ones, as with `size_t`.
        let width_start = font_dict.get_integer_for("FirstChar") as usize;
        let mut width_end = font_dict.get_integer_for("LastChar") as usize;
        if width_start > 255 {
            return;
        }

        let end = width_start + width_array.size();
        if width_end == 0 || width_end >= end {
            width_end = end.wrapping_sub(1);
        }
        let width_end = width_end.min(255);
        // There are none if the last code comes before the first.
        let char_widths = self.char_width.get(width_start..=width_end);
        for (i, char_width) in char_widths.into_iter().flatten().enumerate() {
            char_width.set(width_array.get_integer_at(i) as u16);
        }
    }

    /// `CPDF_FaceBasedSimpleFont::LoadCommon`. `load_glyph_map` is the
    /// virtual function of that name.
    pub(crate) fn load_common(&mut self, load_glyph_map: impl FnOnce(&mut Self)) {
        let font_desc = self.simple.base.font_dict.get_dict_for("FontDescriptor");
        if let Some(font_desc) = &font_desc {
            self.simple.base.load_font_descriptor(font_desc, false);
        }
        self.load_char_widths(font_desc.as_deref());
        let embedded = self.simple.base.font_file.is_some();
        if embedded {
            maybe_remove_subsetted_font_prefix(&mut self.simple.base.base_font_name);
        } else {
            self.load_subst_font();
        }
        if !font_style_is_symbolic(self.simple.base.flags) {
            self.simple.base_encoding = FontEncoding::Standard;
        }
        let is_tt_font = self.simple.base.font.is_tt_font();
        self.simple.load_pdf_encoding(embedded, is_tt_font);
        load_glyph_map(self);
        self.simple.char_names = Vec::new();
        if !self.simple.base.font.has_face() {
            return;
        }

        if font_style_is_all_caps(self.simple.base.flags) {
            for i in (b'a'..=b'z').chain(0xe0..=0xf6).chain(0xf8..=0xfd) {
                let i = usize::from(i);
                if self.glyph_index[i] != Face::INVALID_GLYPH_INDEX && embedded {
                    continue;
                }
                let j = i - 32;
                self.glyph_index[i] = self.glyph_index[j];
                if self.char_width[j].get() != 0 {
                    self.char_width[i].set(self.char_width[j].get());
                    self.char_bbox[i].set(self.char_bbox[j].get());
                }
            }
        }
        check_font_metrics(self);
    }

    /// `CPDF_FaceBasedSimpleFont::LoadSubstFont`
    fn load_subst_font(&mut self) {
        let base = &mut self.simple.base;
        if !self.use_font_width && !font_style_is_fixed_pitch(base.flags) {
            let mut widths = self
                .char_width
                .iter()
                .map(Cell::get)
                .filter(|&width| width != 0 && width != NO_WIDTH);
            if let Some(first) = widths.next()
                && widths.all(|width| width == first)
            {
                base.flags |= FONT_STYLE_FIXED_PITCH;
            }
        }

        let weight = base
            .get_font_weight()
            .filter(|weight| (FONT_WEIGHT_EXTRA_LIGHT..=FONT_WEIGHT_EXTRA_BOLD).contains(weight))
            .unwrap_or(FONT_WEIGHT_NORMAL);
        base.font.load_subst_face(
            &base.font_mgr,
            &base.base_font_name,
            self.is_true_type,
            base.flags,
            weight,
            base.italic_angle,
            CodePage::DefAnsi,
            false,
        );
    }
}

impl FontImpl for FaceBasedSimpleFont {
    fn base(&self) -> &FontBase {
        &self.simple.base
    }

    fn is_unicode_compatible(&self) -> bool {
        self.simple.is_unicode_compatible()
    }

    /// `CPDF_FaceBasedSimpleFont::GlyphFromCharCode`
    fn glyph_from_char_code(&self, charcode: u32) -> (u32, bool) {
        let glyph_index = self.glyph_index.get(charcode as usize);
        (
            glyph_index.copied().unwrap_or(Face::INVALID_GLYPH_INDEX),
            false,
        )
    }

    fn unicode_from_char_code(&self, charcode: u32) -> Vec<u32> {
        self.simple.unicode_from_char_code(charcode)
    }

    fn char_code_from_unicode(&self, unicode: u32) -> Option<u32> {
        self.simple.char_code_from_unicode(unicode)
    }

    /// `CPDF_FaceBasedSimpleFont::HasFontWidths`
    fn has_font_widths(&self) -> bool {
        !self.use_font_width
    }

    /// `CPDF_FaceBasedSimpleFont::GetCharWidth`
    fn get_char_width(&self, charcode: u32) -> i32 {
        let charcode = if charcode > 0xff {
            0
        } else {
            charcode as usize
        };

        let char_width = &self.char_width[charcode];
        if char_width.get() == NO_WIDTH {
            self.load_char_metrics(charcode);
            if char_width.get() == NO_WIDTH {
                char_width.set(0);
            }
        }
        char_width.get().into()
    }

    /// `CPDF_FaceBasedSimpleFont::GetCharBBox`
    fn get_char_bbox(&self, charcode: u32) -> Rect {
        let charcode = if charcode > 0xff {
            0
        } else {
            charcode as usize
        };

        if self.char_bbox[charcode].get().left == -1 {
            self.load_char_metrics(charcode);
        }
        self.char_bbox[charcode].get()
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/font/cpdf_simplefont_unittest.cpp

    use std::rc::Rc;

    use fxge::FontMgr;
    use fxge::font_standard::StandardFont;
    use parser::{Document, Name, Reference, Stream};

    use super::*;

    #[test]
    fn simple_font_test_base_font_name_with_subsetting() {
        let doc = Document::new(None, None);

        // The code being exercised requires valid font data. This is
        // `kFoxitFixedFontData`.
        let font_file_stream = Stream::from_data(
            StandardFont::Courier.get_font_data().to_vec(),
            Dictionary::new(),
        );
        let stream_object_number = doc.add_indirect_object(font_file_stream);
        assert!(stream_object_number > 0);

        let font_descriptor_dict = Dictionary::new();
        font_descriptor_dict.set_for(
            "FontFile",
            Reference::new(Some(doc.holder()), stream_object_number),
        );

        let font_dict = Dictionary::new();
        font_dict.set_for("BaseFont", Name::new("CHEESE+Swiss"));
        font_dict.set_for("FontDescriptor", font_descriptor_dict);

        // `TestSimpleFont`
        let base = FontBase::new(Rc::downgrade(&doc), font_dict, Rc::new(FontMgr::new()));
        let mut font = FaceBasedSimpleFont::new(base, false);
        font.load_common(|_| {});
        assert!(font.is_embedded());
        assert_eq!(font.simple.base.base_font_name, "Swiss");
    }
}
