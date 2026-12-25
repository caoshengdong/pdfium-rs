// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/text_char_pos.cpp, text_char_pos.h

//! A glyph to draw, and where.

use fxcrt::{Matrix, PointF};

/// `TextCharPos`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextCharPos {
    pub origin: PointF,
    pub unicode: u32,
    pub glyph_index: u32,
    pub font_char_width: i32,
    pub fallback_font_position: i32,
    /// Whether `adjust_matrix` applies.
    pub glyph_adjust: bool,
    pub is_cid_font: bool,
    pub adjust_matrix: [f32; 4],
}

impl TextCharPos {
    /// `GetEffectiveMatrix`
    pub fn get_effective_matrix(&self, matrix: &Matrix) -> Matrix {
        let mut new_matrix = Matrix::default();
        if self.glyph_adjust {
            let [a, b, c, d] = self.adjust_matrix;
            new_matrix = Matrix::new(a, b, c, d, 0.0, 0.0);
        }
        new_matrix.concat(matrix);
        new_matrix
    }
}
