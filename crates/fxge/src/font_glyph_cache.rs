// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/cfx_glyphcache.cpp, cfx_glyphcache.h

//! Keeps what was made of the glyphs of a face.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use fxcrt::Matrix;

use crate::font::Font;
use crate::font_face::Face;
use crate::font_glyph_bitmap::GlyphBitmap;
use crate::font_util::FontAntiAliasingMode;
use crate::path::Path;

/// `UniqueKeyGen`: what a glyph bitmap depends on besides the glyph.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SizeKey {
    /// a, b, c and d of the matrix, times 10000.
    matrix: [i32; 4],
    dest_width: i32,
    anti_alias: FontAntiAliasingMode,
    /// Weight, italic angle and whether the font is vertical, of a
    /// substitute font.
    subst_font: Option<(i32, i32, bool)>,
}

impl SizeKey {
    fn new(
        font: &Font,
        matrix: &Matrix,
        dest_width: i32,
        anti_alias: FontAntiAliasingMode,
    ) -> Self {
        // Casts from floating point numbers saturate.
        let scaled = |value: f32| (value * 10000.0) as i32;
        Self {
            matrix: [
                scaled(matrix.a),
                scaled(matrix.b),
                scaled(matrix.c),
                scaled(matrix.d),
            ],
            dest_width,
            anti_alias,
            subst_font: font.get_subst_font().map(|subst_font| {
                (
                    subst_font.get_weight(),
                    subst_font.get_italic_angle(),
                    font.is_vertical(),
                )
            }),
        }
    }
}

type SizeToGlyphMap = HashMap<u32, Option<Rc<GlyphBitmap>>>;
/// <glyph_index, width, weight, angle, vertical>
type PathMapKey = (u32, i32, i32, i32, bool);
/// <glyph_index, dest_width, weight>
type WidthMapKey = (u32, i32, i32);

/// `CFX_GlyphCache`: the bitmaps, paths and widths of the glyphs of a face.
#[derive(Debug)]
pub struct GlyphCache {
    face: Rc<Face>,
    size_map: RefCell<HashMap<SizeKey, SizeToGlyphMap>>,
    path_map: RefCell<HashMap<PathMapKey, Option<Rc<Path>>>>,
    width_map: RefCell<HashMap<WidthMapKey, i32>>,
}

impl GlyphCache {
    /// `CFX_GlyphCache(face)`. Fonts share the one of
    /// [`Face::get_glyph_cache`].
    pub fn new(face: Rc<Face>) -> Self {
        Self {
            face,
            size_map: RefCell::default(),
            path_map: RefCell::default(),
            width_map: RefCell::default(),
        }
    }

    /// `LoadGlyphBitmap`
    #[allow(clippy::too_many_arguments)]
    pub fn load_glyph_bitmap(
        &self,
        font: &Font,
        glyph_index: u32,
        is_cid_font: bool,
        matrix: &Matrix,
        dest_width: i32,
        anti_alias: FontAntiAliasingMode,
    ) -> Option<Rc<GlyphBitmap>> {
        if glyph_index == Face::INVALID_GLYPH_INDEX {
            return None;
        }

        let key = SizeKey::new(font, matrix, dest_width, anti_alias);
        let mut size_map = self.size_map.borrow_mut();
        size_map
            .entry(key)
            .or_default()
            .entry(glyph_index)
            .or_insert_with(|| {
                self.face
                    .render_glyph(
                        glyph_index,
                        is_cid_font,
                        font.is_vertical(),
                        matrix,
                        dest_width,
                        anti_alias,
                        font.get_subst_font(),
                    )
                    .map(Rc::new)
            })
            .clone()
    }

    /// `LoadGlyphPath`
    pub fn load_glyph_path(
        &self,
        font: &Font,
        glyph_index: u32,
        dest_width: i32,
    ) -> Option<Rc<Path>> {
        if glyph_index == Face::INVALID_GLYPH_INDEX {
            return None;
        }

        let subst_font = font.get_subst_font();
        let key = (
            glyph_index,
            dest_width,
            subst_font.map_or(0, |s| s.get_weight()),
            subst_font.map_or(0, |s| s.get_italic_angle()),
            subst_font.is_some() && font.is_vertical(),
        );
        self.path_map
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| {
                font.load_glyph_path_impl(glyph_index, dest_width)
                    .map(Rc::new)
            })
            .clone()
    }

    /// `GetGlyphWidth`
    pub fn get_glyph_width(
        &self,
        font: &Font,
        glyph_index: u32,
        dest_width: i32,
        weight: i32,
    ) -> i32 {
        *self
            .width_map
            .borrow_mut()
            .entry((glyph_index, dest_width, weight))
            .or_insert_with(|| font.get_glyph_width_impl(glyph_index, dest_width, weight))
    }
}
