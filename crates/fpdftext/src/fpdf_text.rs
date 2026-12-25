// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: fpdfsdk/fpdf_text.cpp

//! The functions of PDFium's public header `fpdf_text.h`, as methods of
//! [`TextPage`]. An index that is out of range gives `None`.
//!
//! What only returns what a method in [`textpage`](crate::textpage) does is
//! not repeated: `FPDFText_CountRects` and `FPDFText_GetRect` are
//! [`TextPage::get_rect_array`]. The functions for a search and for web links
//! are the methods of [`TextPageFind`] and [`LinkExtract`].

use font::Font;
use fxcrt::system::FXSYS_PI;
use fxcrt::{ByteString, FloatRect, Matrix, PointF, SizeF};
use page::page::Page;
use page::textobject::TextObject;

use crate::linkextract::LinkExtract;
use crate::textpage::{CharInfo, CharType, TextPage};
use crate::textpagefind::{FindOptions, TextPageFind};
use crate::wide;

/// `CPDF_ViewerPreferences::IsDirectionR2L`
fn is_direction_r2l(page: &Page) -> bool {
    page.get_document()
        .get_root()
        .and_then(|root| root.get_dict_for("ViewerPreferences"))
        .is_some_and(|dict| dict.get_byte_string_for("Direction") == "R2L")
}

/// The red, green, blue and alpha of a color.
fn rgba(color_ref: u32, alpha: f32) -> [u8; 4] {
    let [r, g, b, _] = color_ref.to_le_bytes();
    // `FXSYS_GetUnsignedAlpha`
    [r, g, b, (alpha * 255.0 + 0.5) as u8]
}

impl TextPage {
    /// `FPDFText_LoadPage`: the text of a page, whose content must have been
    /// parsed.
    pub fn load(page: &Page) -> TextPage {
        TextPage::new(page, is_direction_r2l(page))
    }

    /// `FPDFText_CountChars`: the number of characters, among them generated
    /// ones and control characters.
    pub fn count_chars(&self) -> usize {
        self.size()
    }

    /// `FPDFText_GetUnicode`: the character as a `wchar_t`, see
    /// [`CharInfo::unicode`]. PDFium returns 0 for an index out of range.
    pub fn get_unicode(&self, index: usize) -> Option<u32> {
        self.get_char_info(index).map(CharInfo::unicode)
    }

    /// `FPDFText_GetTextObject`
    pub fn get_text_object(&self, index: usize) -> Option<&TextObject> {
        self.get_char_info(index)?.text_object()
    }

    fn is_char_type(&self, index: usize, char_type: CharType) -> Option<bool> {
        Some(self.get_char_info(index)?.char_type() == char_type)
    }

    /// `FPDFText_IsGenerated`: whether the character is not in the file.
    pub fn is_generated(&self, index: usize) -> Option<bool> {
        self.is_char_type(index, CharType::Generated)
    }

    /// `FPDFText_IsHyphen`: whether the character divides a word at the end of
    /// a line.
    pub fn is_hyphen(&self, index: usize) -> Option<bool> {
        self.is_char_type(index, CharType::Hyphen)
    }

    /// `FPDFText_HasUnicodeMapError`: whether the Unicode value of the
    /// character is not known.
    pub fn has_unicode_map_error(&self, index: usize) -> Option<bool> {
        self.is_char_type(index, CharType::NotUnicode)
    }

    /// `FPDFText_GetFontSize`: the size of the font, before the matrix of the
    /// text is applied; 1 for a line break.
    pub fn get_font_size(&self, index: usize) -> Option<f32> {
        self.get_char_font_size(index)
    }

    fn get_font(&self, index: usize) -> Option<&Font> {
        self.get_text_object(index)?.get_font().map(|font| &**font)
    }

    /// `FPDFText_GetFontInfo`: the name of the font and its flags, which are
    /// those of the font descriptor.
    pub fn get_font_info(&self, index: usize) -> Option<(ByteString, u32)> {
        let font = self.get_font(index)?;
        Some((font.get_base_font_name().clone(), font.get_font_flags()))
    }

    /// `FPDFText_GetFontWeight`
    pub fn get_font_weight(&self, index: usize) -> Option<i32> {
        self.get_font(index)?.get_font_weight()
    }

    /// `FPDFText_GetFillColor`: red, green, blue and alpha.
    pub fn get_fill_color(&self, index: usize) -> Option<[u8; 4]> {
        let object = self.get_text_object(index)?;
        Some(rgba(
            object.color_state().get_fill_color_ref(),
            object.general_state().get_fill_alpha(),
        ))
    }

    /// `FPDFText_GetStrokeColor`: red, green, blue and alpha.
    pub fn get_stroke_color(&self, index: usize) -> Option<[u8; 4]> {
        let object = self.get_text_object(index)?;
        Some(rgba(
            object.color_state().get_stroke_color_ref(),
            object.general_state().get_stroke_alpha(),
        ))
    }

    /// `FPDFText_GetCharAngle`: the angle by which the character is turned, in
    /// radians from 0 to 2 pi.
    pub fn get_char_angle(&self, index: usize) -> Option<f32> {
        let matrix = self.get_char_info(index)?.matrix();
        // On the left is our current Matrix and on the right a generic
        // rotation matrix for our coordinate space.
        // | a  b  0 |    | cos(t)  -sin(t)  0 |
        // | c  d  0 |    | sin(t)   cos(t)  0 |
        // | e  f  1 |    |   0        0     1 |
        // Calculate the angle of the vector
        let angle = matrix.c.atan2(matrix.a);
        Some(if angle < 0.0 {
            2.0 * FXSYS_PI + angle
        } else {
            angle
        })
    }

    /// `FPDFText_GetCharBox`: the box around the glyph, in the space of the
    /// page.
    pub fn get_char_box(&self, index: usize) -> Option<FloatRect> {
        self.get_char_info(index).map(|info| *info.char_box())
    }

    /// `FPDFText_GetLooseCharBox`: the box as wide as the advance of the
    /// character and as high as the font.
    pub fn get_loose_char_box(&self, index: usize) -> Option<FloatRect> {
        self.get_char_loose_bounds(index)
    }

    /// `FPDFText_GetMatrix`
    pub fn get_matrix(&self, index: usize) -> Option<Matrix> {
        self.get_char_info(index).map(|info| *info.matrix())
    }

    /// `FPDFText_GetCharOrigin`
    pub fn get_char_origin(&self, index: usize) -> Option<PointF> {
        self.get_char_info(index).map(CharInfo::origin)
    }

    /// `FPDFText_GetCharIndexAtPos`: the character at a point of the page, or
    /// the one that is nearest. The tolerances are the width and the height
    /// of the area around the point in which it may be.
    pub fn get_char_index_at_pos(
        &self,
        x: f64,
        y: f64,
        x_tolerance: f64,
        y_tolerance: f64,
    ) -> Option<usize> {
        self.get_index_at_pos(
            PointF::new(x as f32, y as f32),
            SizeF::new(x_tolerance as f32, y_tolerance as f32),
        )
    }

    /// `FPDFText_GetText`: the text of a range as PDFium returns it, in UTF-16
    /// and without the terminator. A character above U+FFFF that is one entry
    /// is left out, and one that is a surrogate pair is there.
    /// [`get_page_text`](Self::get_page_text) has both.
    pub fn get_text(&self, start_index: usize, char_count: usize) -> Vec<u16> {
        wide::to_ucs2(self.page_text(start_index, char_count))
    }

    /// `FPDFText_GetBoundedText`: the text in a rectangle of the page.
    pub fn get_bounded_text(&self, left: f64, top: f64, right: f64, bottom: f64) -> String {
        self.get_text_by_rect(&FloatRect::new(
            left as f32,
            bottom as f32,
            right as f32,
            top as f32,
        ))
    }

    /// `FPDFText_FindStart`: a search, see [`TextPageFind::create`]. PDFium's
    /// -1 for the end of the page is `None` for `start_index`.
    pub fn find_start(
        &self,
        find_what: &str,
        options: FindOptions,
        start_index: Option<usize>,
    ) -> TextPageFind {
        TextPageFind::create(self, find_what, options, start_index)
    }

    /// `FPDFLink_LoadWebLinks`: the web and mail addresses in the text.
    pub fn load_web_links(&self) -> LinkExtract {
        LinkExtract::new(self)
    }
}
