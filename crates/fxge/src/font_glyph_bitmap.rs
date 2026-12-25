// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/cfx_glyphbitmap.cpp, cfx_glyphbitmap.h

//! A rendered glyph.

use fxcrt::Point;

use crate::dib::dibitmap::DIBitmap;

/// `CFX_GlyphBitmap`
#[derive(Debug)]
pub struct GlyphBitmap {
    top_left_origin: Point,
    bitmap: DIBitmap,
}

impl GlyphBitmap {
    /// `CFX_GlyphBitmap(top_left_origin, bitmap)`
    pub fn new(top_left_origin: Point, bitmap: DIBitmap) -> Self {
        Self {
            top_left_origin,
            bitmap,
        }
    }

    /// `GetBitmap`: a mask of 1 or 8 bits per pixel.
    pub fn get_bitmap(&self) -> &DIBitmap {
        &self.bitmap
    }

    /// `top_left_origin`: how far the bitmap starts to the right of the
    /// origin of the glyph, and how far above it.
    pub fn top_left_origin(&self) -> Point {
        self.top_left_origin
    }
}
