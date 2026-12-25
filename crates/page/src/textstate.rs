// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_textstate.cpp, cpdf_textstate.h

//! `CPDF_TextState`: the text part of the graphics state: the font, its
//! size, the spacing, the rendering mode and the text matrix.

use std::rc::Rc;

use font::Font;

/// `TextRenderingMode`. See PDF Reference 1.7, page 402, table 5.3.
/// (`MODE_UNKNOWN`, which only the public API uses, is left out.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextRenderingMode {
    #[default]
    Fill = 0,
    Stroke = 1,
    FillStroke = 2,
    Invisible = 3,
    FillClip = 4,
    StrokeClip = 5,
    FillStrokeClip = 6,
    Clip = 7,
}

impl TextRenderingMode {
    /// `SetTextRenderingModeFromInt`
    pub fn from_int(mode: i32) -> Option<TextRenderingMode> {
        Some(match mode {
            0 => TextRenderingMode::Fill,
            1 => TextRenderingMode::Stroke,
            2 => TextRenderingMode::FillStroke,
            3 => TextRenderingMode::Invisible,
            4 => TextRenderingMode::FillClip,
            5 => TextRenderingMode::StrokeClip,
            6 => TextRenderingMode::FillStrokeClip,
            7 => TextRenderingMode::Clip,
            _ => return None,
        })
    }

    /// `TextRenderingModeIsClipMode`
    pub fn is_clip_mode(self) -> bool {
        matches!(
            self,
            TextRenderingMode::FillClip
                | TextRenderingMode::StrokeClip
                | TextRenderingMode::FillStrokeClip
                | TextRenderingMode::Clip
        )
    }

    /// `TextRenderingModeIsStrokeMode`
    pub fn is_stroke_mode(self) -> bool {
        matches!(
            self,
            TextRenderingMode::Stroke
                | TextRenderingMode::FillStroke
                | TextRenderingMode::StrokeClip
                | TextRenderingMode::FillStrokeClip
        )
    }
}

/// `CPDF_TextState::TextData`
///
/// When PDFium copies it, it asks the page data for the font of the font's
/// dictionary again. That is the same font, as the page data keeps it, so
/// the font is just shared here.
#[derive(Debug, Clone)]
struct TextData {
    font: Option<Rc<Font>>,
    font_size: f32,
    char_space: f32,
    word_space: f32,
    text_rendering_mode: TextRenderingMode,
    matrix: [f32; 4],
    ctm: [f32; 4],
}

impl Default for TextData {
    fn default() -> Self {
        TextData {
            font: None,
            font_size: 1.0,
            char_space: 0.0,
            word_space: 0.0,
            text_rendering_mode: TextRenderingMode::Fill,
            matrix: [1.0, 0.0, 0.0, 1.0],
            ctm: [1.0, 0.0, 0.0, 1.0],
        }
    }
}

/// `CPDF_TextState`: a `SharedCopyOnWrite<TextData>`. PDFium needs data in
/// all getters; without it they return the initial values here.
#[derive(Debug, Clone, Default)]
pub struct TextState {
    ref_: Option<Rc<TextData>>,
}

impl TextState {
    /// `CPDF_TextState()`: a state that has no data yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// `CPDF_TextState::Emplace`
    pub fn emplace(&mut self) {
        self.ref_ = Some(Rc::default());
    }

    fn get_private_copy(&mut self) -> &mut TextData {
        Rc::make_mut(self.ref_.get_or_insert_with(Default::default))
    }

    /// `CPDF_TextState::GetFont`
    pub fn get_font(&self) -> Option<&Rc<Font>> {
        self.ref_.as_ref()?.font.as_ref()
    }

    /// `CPDF_TextState::SetFont`
    pub fn set_font(&mut self, font: Option<Rc<Font>>) {
        self.get_private_copy().font = font;
    }

    /// `CPDF_TextState::GetFontSize`
    pub fn get_font_size(&self) -> f32 {
        self.ref_.as_ref().map_or(1.0, |data| data.font_size)
    }

    /// `CPDF_TextState::SetFontSize`
    pub fn set_font_size(&mut self, size: f32) {
        if self.ref_.is_none() || self.get_font_size() != size {
            self.get_private_copy().font_size = size;
        }
    }

    /// `CPDF_TextState::GetMatrix`: a, c, b and d of the text matrix.
    pub fn get_matrix(&self) -> [f32; 4] {
        self.ref_
            .as_ref()
            .map_or([1.0, 0.0, 0.0, 1.0], |data| data.matrix)
    }

    /// `CPDF_TextState::GetMutableMatrix`: sets a, c, b and d of the text
    /// matrix.
    pub fn set_matrix(&mut self, matrix: [f32; 4]) {
        self.get_private_copy().matrix = matrix;
    }

    /// `CPDF_TextState::GetCharSpace`
    pub fn get_char_space(&self) -> f32 {
        self.ref_.as_ref().map_or(0.0, |data| data.char_space)
    }

    /// `CPDF_TextState::SetCharSpace`
    pub fn set_char_space(&mut self, space: f32) {
        if self.ref_.is_none() || self.get_char_space() != space {
            self.get_private_copy().char_space = space;
        }
    }

    /// `CPDF_TextState::GetWordSpace`
    pub fn get_word_space(&self) -> f32 {
        self.ref_.as_ref().map_or(0.0, |data| data.word_space)
    }

    /// `CPDF_TextState::SetWordSpace`
    pub fn set_word_space(&mut self, space: f32) {
        if self.ref_.is_none() || self.get_word_space() != space {
            self.get_private_copy().word_space = space;
        }
    }

    /// `CPDF_TextState::GetFontSizeH`
    pub fn get_font_size_h(&self) -> f32 {
        let matrix = self.get_matrix();
        (matrix[0].hypot(matrix[2]) * self.get_font_size()).abs()
    }

    /// `CPDF_TextState::GetTextMode`
    pub fn get_text_mode(&self) -> TextRenderingMode {
        self.ref_
            .as_ref()
            .map_or(TextRenderingMode::Fill, |data| data.text_rendering_mode)
    }

    /// `CPDF_TextState::SetTextMode`
    pub fn set_text_mode(&mut self, mode: TextRenderingMode) {
        if self.ref_.is_none() || self.get_text_mode() != mode {
            self.get_private_copy().text_rendering_mode = mode;
        }
    }

    /// `CPDF_TextState::GetCTM`: a, c, b and d of the transformation matrix
    /// at the time a text that is stroked was shown.
    pub fn get_ctm(&self) -> [f32; 4] {
        self.ref_
            .as_ref()
            .map_or([1.0, 0.0, 0.0, 1.0], |data| data.ctm)
    }

    /// `CPDF_TextState::GetMutableCTM`: sets a, c, b and d of the
    /// transformation matrix.
    pub fn set_ctm(&mut self, ctm: [f32; 4]) {
        self.get_private_copy().ctm = ctm;
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;

    #[test]
    fn rendering_modes() {
        assert_eq!(TextRenderingMode::from_int(-1), None);
        assert_eq!(TextRenderingMode::from_int(8), None);
        let modes: Vec<_> = (0..8)
            .map(|i| TextRenderingMode::from_int(i).unwrap())
            .collect();
        for (i, mode) in modes.iter().enumerate() {
            assert_eq!(*mode as usize, i);
            assert_eq!(mode.is_clip_mode(), i >= 4);
            assert_eq!(mode.is_stroke_mode(), matches!(i, 1 | 2 | 5 | 6));
        }
    }

    #[test]
    fn copy_on_write() {
        let mut state = TextState::new();
        assert_eq!(state.get_font_size(), 1.0);
        state.set_font_size(12.0);
        state.set_matrix([3.0, 0.0, 4.0, 1.0]);
        assert_eq!(state.get_font_size_h(), 60.0);
        let copy = state.clone();
        state.set_char_space(2.0);
        state.set_word_space(3.0);
        state.set_text_mode(TextRenderingMode::Clip);
        assert_eq!(copy.get_char_space(), 0.0);
        assert_eq!(copy.get_word_space(), 0.0);
        assert_eq!(copy.get_text_mode(), TextRenderingMode::Fill);
        assert_eq!(state.get_font_size(), 12.0);
        assert!(state.get_font().is_none());
    }
}
