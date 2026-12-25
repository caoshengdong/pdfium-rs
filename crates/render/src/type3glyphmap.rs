// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/render/cpdf_type3glyphmap.cpp, cpdf_type3glyphmap.h

//! `CPDF_Type3GlyphMap`: the bitmaps of the glyphs of a Type 3 font at one
//! size, and the heights that their edges are moved to.

use std::collections::BTreeMap;
use std::rc::Rc;

use fxcrt::system::fxsys_roundf;
use fxge::font_glyph_bitmap::GlyphBitmap;

/// `kType3MaxBlues`
const TYPE3_MAX_BLUES: usize = 16;

/// `AdjustBlueHelper`
fn adjust_blue_helper(pos: f32, blues: &mut Vec<i32>) -> i32 {
    let mut min_distance = 1000000.0_f32;
    let mut closest_pos = None;
    for &blue in blues.iter() {
        let distance = (pos - blue as f32).abs();
        if distance < min_distance.min(0.8) {
            min_distance = distance;
            closest_pos = Some(blue);
        }
    }
    if let Some(closest_pos) = closest_pos {
        return closest_pos;
    }
    let new_pos = fxsys_roundf(pos);
    if blues.len() < TYPE3_MAX_BLUES {
        blues.push(new_pos);
    }
    new_pos
}

/// `CPDF_Type3GlyphMap`
#[derive(Default)]
pub struct Type3GlyphMap {
    top_blue: Vec<i32>,
    bottom_blue: Vec<i32>,
    /// A glyph without a bitmap is not there: PDFium has a null pointer in
    /// the map, and looks at it as if there was nothing.
    glyph_map: BTreeMap<u32, Rc<GlyphBitmap>>,
}

impl Type3GlyphMap {
    /// `CPDF_Type3GlyphMap()`
    pub fn new() -> Self {
        Self::default()
    }

    /// `CPDF_Type3GlyphMap::AdjustBlue`: the whole numbers for the top and
    /// the bottom of a glyph, the same ones for glyphs that are almost as
    /// high.
    pub fn adjust_blue(&mut self, top: f32, bottom: f32) -> (i32, i32) {
        (
            adjust_blue_helper(top, &mut self.top_blue),
            adjust_blue_helper(bottom, &mut self.bottom_blue),
        )
    }

    /// `CPDF_Type3GlyphMap::GetBitmap`
    pub fn get_bitmap(&self, charcode: u32) -> Option<Rc<GlyphBitmap>> {
        self.glyph_map.get(&charcode).cloned()
    }

    /// `CPDF_Type3GlyphMap::SetBitmap`
    pub fn set_bitmap(&mut self, charcode: u32, bitmap: Rc<GlyphBitmap>) {
        self.glyph_map.insert(charcode, bitmap);
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;

    #[test]
    fn blues() {
        let mut map = Type3GlyphMap::new();
        assert_eq!(map.adjust_blue(10.4, -2.5), (10, -3));
        // Within 0.8 of what is there; the bottom is far away.
        assert_eq!(map.adjust_blue(10.7, 1.2), (10, 1));
        assert_eq!(map.adjust_blue(10.9, 1.2), (11, 1));
        // The closest one.
        assert_eq!(map.adjust_blue(10.55, 1.2), (11, 1));
        // No more than 16 are kept.
        for i in 0..20 {
            map.adjust_blue(100.0 + 10.0 * i as f32, 0.0);
        }
        assert_eq!(map.top_blue.len(), 16);
        assert_eq!(map.adjust_blue(f32::NAN, 1.0), (0, 1));
    }
}
