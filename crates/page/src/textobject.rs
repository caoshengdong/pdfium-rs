// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_textobject.cpp, cpdf_textobject.h

//! `CPDF_TextObject`: a string that is shown, as character codes of its
//! font and where they are.
//!
//! `SetAbsolutePositions`, which only editing uses, is left out.

use std::rc::Rc;

use font::{CidFont, Font};
use fxcrt::{ByteString, FloatRect, Matrix, PointF};

use crate::pageobject::{NO_CONTENT_STREAM, PageObjectBase, impl_page_object};
use crate::textstate::TextRenderingMode;
use crate::util::{std_max, std_min};

/// `IsLatinWord`
fn is_latin_word(unicode: u16) -> bool {
    unicode != 0x20 && unicode <= 0x28FF
}

/// `IsVertWritingCIDFont`: the font as a CID font, if it is one that writes
/// vertically.
fn as_vert_writing_cid_font(font: &Font) -> Option<&CidFont> {
    font.as_cid_font().filter(|_| font.is_vert_writing())
}

/// `GetWordSpaceIfNeeded`
fn get_word_space_if_needed(cid_font: Option<&CidFont>, char_code: u32, word_space: f32) -> f32 {
    let space = u32::from(b' ');
    if char_code == space && cid_font.is_none_or(|font| font.get_char_size(space) == 1) {
        return word_space;
    }
    0.0
}

/// `CPDF_TextObject::Item`: a character code and where it is, before the
/// text matrix is applied.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextObjectItem {
    pub char_code: u32,
    pub origin: PointF,
}

/// `CPDF_TextObject`
///
/// For a text object with N characters:
/// - `char_codes` has N elements.
/// - `char_kernings` has N elements, where each value is the adjustment
///   applied after the character at the same index. The last element always
///   has a value of 0.
/// - `char_positions` has N elements, where each value is the horizontal or
///   vertical offsets for the character at the same index, depending on text
///   direction. The first element is always 0.
#[derive(Debug)]
pub struct TextObject {
    base: PageObjectBase,
    pos: PointF,
    char_codes: Vec<u32>,
    char_kernings: Vec<f32>,
    char_positions: Vec<f32>,
}

impl_page_object!(TextObject);

impl Default for TextObject {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for TextObject {
    /// `CPDF_TextObject::Clone`: a new object that belongs to no content
    /// stream and has no marks and no resource name.
    fn clone(&self) -> Self {
        TextObject {
            base: self.base.copy_data(),
            pos: self.pos,
            char_codes: self.char_codes.clone(),
            char_kernings: self.char_kernings.clone(),
            char_positions: self.char_positions.clone(),
        }
    }
}

impl TextObject {
    /// `CPDF_TextObject()`
    pub fn new() -> Self {
        Self::with_content_stream(NO_CONTENT_STREAM)
    }

    /// `CPDF_TextObject(int32_t content_stream)`
    pub fn with_content_stream(content_stream: i32) -> Self {
        TextObject {
            base: PageObjectBase::new(content_stream),
            pos: PointF::default(),
            char_codes: Vec::new(),
            char_kernings: Vec::new(),
            char_positions: Vec::new(),
        }
    }

    /// `CPDF_TextObject::Transform`
    pub fn transform(&mut self, matrix: &Matrix) {
        let text_matrix = self.get_text_matrix() * *matrix;
        self.set_text_matrix(&text_matrix);
        self.set_dirty(true);
    }

    /// `CPDF_TextObject::CountItems`
    pub fn count_items(&self) -> usize {
        self.char_codes.len()
    }

    /// `CPDF_TextObject::GetItemInfo`. An item there is not is all zeros.
    pub fn get_item_info(&self, index: usize) -> TextObjectItem {
        let (Some(&char_code), Some(&position)) =
            (self.char_codes.get(index), self.char_positions.get(index))
        else {
            return TextObjectItem::default();
        };

        let Some(cid_font) = self
            .get_font()
            .and_then(|font| as_vert_writing_cid_font(font))
        else {
            return TextObjectItem {
                char_code,
                origin: PointF::new(position, 0.0),
            };
        };

        let cid = cid_font.cid_from_char_code(char_code);
        let vertical_origin = cid_font.get_vert_origin(cid);
        let font_size = self.get_font_size();
        TextObjectItem {
            char_code,
            origin: PointF::new(
                0.0 - font_size * f32::from(vertical_origin.x) / 1000.0,
                position - font_size * f32::from(vertical_origin.y) / 1000.0,
            ),
        }
    }

    /// `CPDF_TextObject::CharCount`
    pub fn char_count(&self) -> usize {
        self.char_codes.len()
    }

    /// `CPDF_TextObject::GetCharCode`
    pub fn get_char_code(&self, index: usize) -> Option<u32> {
        self.char_codes.get(index).copied()
    }

    /// `CPDF_TextObject::GetCharInfo`
    pub fn get_char_info(&self, index: usize) -> TextObjectItem {
        self.get_item_info(index)
    }

    /// `CPDF_TextObject::GetCharWidth`: the advance of a character, in the
    /// direction of the writing.
    pub fn get_char_width(&self, char_code: u32) -> f32 {
        let font_size = self.get_font_size() / 1000.0;
        let Some(font) = self.get_font() else {
            return 0.0;
        };
        let Some(cid_font) = as_vert_writing_cid_font(font) else {
            return font.get_char_width(char_code) as f32 * font_size;
        };

        let cid = cid_font.cid_from_char_code(char_code);
        f32::from(cid_font.get_vert_width(cid)) * font_size
    }

    /// The characters as `CountWords` and `GetWordString` see them: the
    /// first UTF-32 unit of each, cut to 16 bits, and the number of the word
    /// they are in or after.
    fn words(&self) -> impl Iterator<Item = (u16, i32)> {
        let font = self.get_font().cloned();
        let mut is_in_latin_word = false;
        let mut word_count = 0;
        self.char_codes.iter().map(move |&char_code| {
            let unicode = font.as_ref().map_or(0, |font| {
                font.unicode_from_char_code_wide(char_code)
                    .first()
                    .copied()
                    .unwrap_or(0) as u16
            });
            let is_latin = is_latin_word(unicode);
            if !is_latin || !is_in_latin_word {
                is_in_latin_word = is_latin;
                if unicode != 0x20 {
                    word_count += 1;
                }
            }
            (unicode, word_count)
        })
    }

    /// `CPDF_TextObject::CountWords`: the number of words; a character that
    /// is above U+28FF, such as a Chinese one, is a word of its own.
    pub fn count_words(&self) -> i32 {
        self.words().last().map_or(0, |(_, word_count)| word_count)
    }

    /// `CPDF_TextObject::GetWordString`: a word, with the spaces after it.
    pub fn get_word_string(&self, word_index: i32) -> String {
        self.words()
            .filter(|(_, word_count)| word_count - 1 == word_index)
            .map(|(unicode, _)| {
                char::from_u32(u32::from(unicode)).unwrap_or(char::REPLACEMENT_CHARACTER)
            })
            .collect()
    }

    /// `CPDF_TextObject::GetPos`: where the text begins, in the space of the
    /// page or the form it is in.
    pub fn get_pos(&self) -> PointF {
        self.pos
    }

    /// `CPDF_TextObject::SetPosition`
    pub fn set_position(&mut self, pos: PointF) {
        self.pos = pos;
    }

    /// `CPDF_TextObject::GetTextMatrix`: the matrix of the text without the
    /// font size.
    pub fn get_text_matrix(&self) -> Matrix {
        let text_matrix = self.text_state().get_matrix();
        Matrix::new(
            text_matrix[0],
            text_matrix[2],
            text_matrix[1],
            text_matrix[3],
            self.pos.x,
            self.pos.y,
        )
    }

    /// `CPDF_TextObject::SetTextMatrix`
    pub fn set_text_matrix(&mut self, matrix: &Matrix) {
        self.mutable_text_state()
            .set_matrix([matrix.a, matrix.c, matrix.b, matrix.d]);
        self.pos = PointF::new(matrix.e, matrix.f);
        self.calc_position_data_internal();
    }

    /// `CPDF_TextObject::GetFont`. A text of a page always has one.
    pub fn get_font(&self) -> Option<&Rc<Font>> {
        self.text_state().get_font()
    }

    /// `CPDF_TextObject::GetFontSize`
    pub fn get_font_size(&self) -> f32 {
        self.text_state().get_font_size()
    }

    /// `CPDF_TextObject::GetTextRenderMode`
    pub fn get_text_render_mode(&self) -> TextRenderingMode {
        self.text_state().get_text_mode()
    }

    /// `CPDF_TextObject::SetTextRenderMode`
    pub fn set_text_render_mode(&mut self, mode: TextRenderingMode) {
        self.mutable_text_state().set_text_mode(mode);
        self.set_dirty(true);
    }

    /// `CPDF_TextObject::GetCharCodes`
    pub fn get_char_codes(&self) -> &[u32] {
        &self.char_codes
    }

    /// `CPDF_TextObject::GetCharKernings`
    pub fn get_char_kernings(&self) -> &[f32] {
        &self.char_kernings
    }

    /// `CPDF_TextObject::GetCharPositions`
    pub fn get_char_positions(&self) -> &[f32] {
        &self.char_positions
    }

    /// `CPDF_TextObject::SetSegments`: sets the strings of the text, with
    /// the adjustments between them. `kernings` that are missing are 0.
    pub fn set_segments(&mut self, strings: &[ByteString], kernings: &[f32]) {
        let Some(font) = self.get_font().cloned() else {
            return;
        };
        self.char_codes.clear();
        self.char_kernings.clear();
        for (i, segment) in strings.iter().enumerate() {
            let mut offset = 0;
            while offset < segment.get_length() {
                let last_offset = offset;
                self.char_codes
                    .push(font.get_next_char(segment, &mut offset));
                if offset <= last_offset {
                    break;
                }
            }
            self.char_kernings.resize(self.char_codes.len(), 0.0);
            if i + 1 != strings.len()
                && let Some(last) = self.char_kernings.last_mut()
            {
                *last = kernings.get(i).copied().unwrap_or(0.0);
            }
        }
        self.char_positions = vec![0.0; self.char_codes.len()];
    }

    /// `CPDF_TextObject::SetText`
    pub fn set_text(&mut self, str: &ByteString) {
        self.set_segments(std::slice::from_ref(str), &[]);
        self.calc_position_data_internal();
        self.set_dirty(true);
    }

    /// `CPDF_TextObject::CalcPositionData`: works out where the characters
    /// are and the boxes of the object. Returns how far the text went.
    pub fn calc_position_data(&mut self, horz_scale: f32) -> PointF {
        let current_position = self.calc_position_data_internal();
        if self
            .get_font()
            .is_some_and(|font| as_vert_writing_cid_font(font).is_some())
        {
            return PointF::new(0.0, current_position);
        }
        PointF::new(current_position * horz_scale, 0.0)
    }

    /// `CPDF_TextObject::CalcPositionDataInternal`
    fn calc_position_data_internal(&mut self) -> f32 {
        let Some(font) = self.get_font().cloned() else {
            return 0.0;
        };
        let mut current_position = 0.0_f32;
        let mut min_x = 10000.0_f32;
        let mut max_x = -10000.0_f32;
        let mut min_y = 10000.0_f32;
        let mut max_y = -10000.0_f32;
        let cid_font = font.as_cid_font();
        let vert_writing_font = as_vert_writing_cid_font(&font);
        let font_size = self.get_font_size();
        let char_space = self.text_state().get_char_space();
        let word_space = self.text_state().get_word_space();

        for ((&char_code, &kerning), position) in self
            .char_codes
            .iter()
            .zip(&self.char_kernings)
            .zip(&mut self.char_positions)
        {
            *position = current_position;

            let mut char_rect = font.get_char_bbox(char_code);
            let char_width;
            if let Some(vert_font) = vert_writing_font {
                let cid = vert_font.cid_from_char_code(char_code);
                let vertical_origin = vert_font.get_vert_origin(cid);
                char_rect.offset(-i32::from(vertical_origin.x), -i32::from(vertical_origin.y));
                let left = char_rect.left as f32;
                let right = char_rect.right as f32;
                min_x = std_min(std_min(min_x, left), right);
                max_x = std_max(std_max(max_x, left), right);
                let char_top = current_position + char_rect.top as f32 * font_size / 1000.0;
                let char_bottom = current_position + char_rect.bottom as f32 * font_size / 1000.0;
                min_y = std_min(std_min(min_y, char_top), char_bottom);
                max_y = std_max(std_max(max_y, char_top), char_bottom);
                char_width = f32::from(vert_font.get_vert_width(cid)) * font_size / 1000.0;
            } else {
                let top = char_rect.top as f32;
                let bottom = char_rect.bottom as f32;
                min_y = std_min(std_min(min_y, top), bottom);
                max_y = std_max(std_max(max_y, top), bottom);
                let char_left = current_position + char_rect.left as f32 * font_size / 1000.0;
                let char_right = current_position + char_rect.right as f32 * font_size / 1000.0;
                min_x = std_min(std_min(min_x, char_left), char_right);
                max_x = std_max(std_max(max_x, char_left), char_right);
                char_width = font.get_char_width(char_code) as f32 * font_size / 1000.0;
            }
            current_position += char_width;
            current_position += get_word_space_if_needed(cid_font, char_code, word_space);
            current_position += char_space;
            current_position -= (kerning * font_size) / 1000.0;
        }

        if vert_writing_font.is_some() {
            min_x = min_x * font_size / 1000.0;
            max_x = max_x * font_size / 1000.0;
        } else {
            min_y = min_y * font_size / 1000.0;
            max_y = max_y * font_size / 1000.0;
        }

        let original_rect = FloatRect::new(min_x, min_y, max_x, max_y);
        self.set_original_rect(&original_rect);
        let mut rect = self.get_text_matrix().transform_rect(&original_rect);
        if self.text_state().get_text_mode().is_stroke_mode() {
            let half_width = self.graph_state().line_width() / 2.0;
            rect.inflate(half_width, half_width);
        }
        self.set_rect(&rect);

        current_position
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;
    use crate::docpagedata::DocPageData;
    use crate::test_support::{dict, int, name, nums, test_document};

    fn text_object(entries: Vec<(&str, parser::Object)>) -> TextObject {
        let doc = test_document();
        let page_data = DocPageData::from_document(&doc).unwrap();
        let mut font_dict = vec![
            ("Type", name("Font")),
            ("Subtype", name("Type1")),
            ("BaseFont", name("Helvetica")),
            ("FirstChar", int(32)),
            ("Widths", nums(&[250.0; 96])),
        ];
        font_dict.extend(entries);
        let mut text = TextObject::new();
        text.mutable_text_state()
            .set_font(page_data.get_font(&dict(font_dict)));
        text.mutable_text_state().set_font_size(10.0);
        text
    }

    #[test]
    fn without_font() {
        let mut text = TextObject::new();
        text.set_text(&"abc".into());
        text.transform(&Matrix::new(1.0, 0.0, 0.0, 1.0, 5.0, 5.0));
        assert_eq!(text.count_items(), 0);
        assert_eq!(text.count_words(), 0);
        assert_eq!(text.get_char_width(65), 0.0);
        assert_eq!(text.get_item_info(0), TextObjectItem::default());
    }

    #[test]
    fn positions_and_kernings() {
        let mut text = text_object(vec![]);
        text.set_segments(
            &["ab".into(), "c".into(), " d".into()],
            &[-100.0, 50.0, 7.0],
        );
        assert_eq!(text.get_char_codes(), [97, 98, 99, 32, 100]);
        assert_eq!(text.get_char_kernings(), [0.0, -100.0, 50.0, 0.0, 0.0]);
        text.mutable_text_state().set_word_space(3.0);
        text.mutable_text_state().set_char_space(0.5);
        let end = text.calc_position_data(2.0);
        // Each character is 2.5 wide and has 0.5 after it.
        assert_eq!(text.get_char_positions(), [0.0, 3.0, 7.0, 9.5, 15.5]);
        assert_eq!(end, PointF::new(37.0, 0.0));
        assert_eq!(text.get_item_info(4).char_code, 100);
        assert_eq!(text.get_item_info(4).origin, PointF::new(15.5, 0.0));
        assert_eq!(text.get_char_code(5), None);
        assert_eq!(text.get_char_width(97), 2.5);

        // A clone is another object.
        text.set_resource_name(&"F1".into());
        text.set_content_stream(4);
        let clone = text.clone();
        assert_eq!(clone.get_char_codes(), text.get_char_codes());
        assert_eq!(clone.get_rect(), text.get_rect());
        assert_eq!(clone.get_content_stream(), NO_CONTENT_STREAM);
        assert!(clone.get_resource_name().is_empty());
        assert!(clone.is_dirty());
    }

    #[test]
    fn words() {
        let mut text = text_object(vec![("Encoding", name("WinAnsiEncoding"))]);
        text.set_text(&"Hello,  World ".into());
        assert_eq!(text.count_words(), 2);
        assert_eq!(text.get_word_string(0), "Hello,  ");
        assert_eq!(text.get_word_string(1), "World ");
        assert_eq!(text.get_word_string(2), "");
    }
}
