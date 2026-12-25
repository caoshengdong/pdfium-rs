// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/text_glyph_pos.cpp, text_glyph_pos.h

//! The bitmap of a glyph, and where to draw it.

use std::rc::Rc;

use fxcrt::{Point, PointF};

use crate::font_glyph_bitmap::GlyphBitmap;

/// `TextGlyphPos`
#[derive(Clone, Debug, Default)]
pub struct TextGlyphPos {
    pub glyph: Option<Rc<GlyphBitmap>>,
    pub origin: Point,
    pub device_origin: PointF,
}

impl TextGlyphPos {
    /// `GetOrigin`: where the top left corner of the bitmap goes, with
    /// `offset` taken off; `None` without a bitmap or on overflow.
    pub fn get_origin(&self, offset: Point) -> Option<Point> {
        let top_left_origin = self.glyph.as_ref()?.top_left_origin();
        let x = self
            .origin
            .x
            .checked_add(top_left_origin.x)?
            .checked_sub(offset.x)?;
        let y = self
            .origin
            .y
            .checked_sub(top_left_origin.y)?
            .checked_sub(offset.y)?;
        Some(Point { x, y })
    }
}
