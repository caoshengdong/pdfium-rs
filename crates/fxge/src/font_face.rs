// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/cfx_face.cpp, cfx_face.h

//! A font file and what PDFium asks of it.
//!
//! PDFium's class is a layer over FreeType. What it only passes on, the
//! `face` crate does; this adds the glyph bitmaps, the glyph paths and the
//! tables that have their own readers here.
//!
//! PDFium applies the instructions of TrueType fonts and the hints of OpenType
//! CFF fonts when it draws a glyph bitmap. The `face` crate does the former
//! only, so the glyphs of CFF fonts are drawn as they are designed.

use std::cell::RefCell;
use std::fmt;
use std::ops::Deref;
use std::rc::{Rc, Weak};

use face::{FaceData, FixedMatrix, Glyph, OutlineSink, Vector};
use fxcrt::safe_types::CheckedNumeric;
use fxcrt::{Matrix, Point, PointF};

use crate::dib::dibitmap::DIBitmap;
use crate::dib::fx_dib::DibFormat;
use crate::font_glyph_bitmap::GlyphBitmap;
use crate::font_glyph_cache::GlyphCache;
use crate::font_gsub_table::CttGsubTable;
use crate::font_mapper::FontCacheEntry;
use crate::font_name_table::CttNameTable;
use crate::font_raster::{is_matrix_applied, render_glyph};
use crate::font_subst::SubstFont;
use crate::font_util::{
    FONT_STYLE_FIXED_PITCH, FONT_STYLE_FORCE_BOLD, FONT_STYLE_ITALIC, FONT_STYLE_SERIF,
    FONT_STYLE_SYMBOLIC, FontAntiAliasingMode, make_tag,
};
use crate::path::{Path, PathPointType};

const COORD_UNIT: f32 = 64.0 * 64.0;

/// `OUTLINE_PARAMS` and the functions that fill it.
struct OutlineParams {
    path: Path,
    cur_x: i64,
    cur_y: i64,
}

fn to_point(x: i64, y: i64) -> PointF {
    PointF {
        x: x as f32 / COORD_UNIT,
        y: y as f32 / COORD_UNIT,
    }
}

impl OutlineParams {
    /// `Outline_CheckEmptyContour`
    fn check_empty_contour(&mut self) {
        let points = self.path.points_mut();
        let mut size = points.len();

        if size >= 2
            && points[size - 2].is_type_and_open(PathPointType::Move)
            && points[size - 2].point == points[size - 1].point
        {
            size -= 2;
        }
        if size >= 4
            && points[size - 4].is_type_and_open(PathPointType::Move)
            && points[size - 3].is_type_and_open(PathPointType::Bezier)
            && points[size - 3].point == points[size - 4].point
            && points[size - 2].point == points[size - 4].point
            && points[size - 1].point == points[size - 4].point
        {
            size -= 4;
        }
        points.truncate(size);
    }

    fn append(&mut self, x: i64, y: i64, point_type: PathPointType) {
        self.path.append_point(to_point(x, y), point_type);
    }

    fn set_current(&mut self, to: Vector) {
        self.cur_x = to.x;
        self.cur_y = to.y;
    }
}

impl OutlineSink for OutlineParams {
    /// `Outline_MoveTo`
    fn move_to(&mut self, to: Vector) {
        self.check_empty_contour();

        self.path.close_path();
        self.append(to.x, to.y, PathPointType::Move);
        self.set_current(to);
    }

    /// `Outline_LineTo`
    fn line_to(&mut self, to: Vector) {
        self.append(to.x, to.y, PathPointType::Line);
        self.set_current(to);
    }

    /// `Outline_ConicTo`
    fn conic_to(&mut self, control: Vector, to: Vector) {
        self.append(
            self.cur_x + (control.x - self.cur_x) * 2 / 3,
            self.cur_y + (control.y - self.cur_y) * 2 / 3,
            PathPointType::Bezier,
        );
        self.append(
            control.x + (to.x - control.x) / 3,
            control.y + (to.y - control.y) / 3,
            PathPointType::Bezier,
        );
        self.append(to.x, to.y, PathPointType::Bezier);
        self.set_current(to);
    }

    /// `Outline_CubicTo`
    fn cubic_to(&mut self, control1: Vector, control2: Vector, to: Vector) {
        self.append(control1.x, control1.y, PathPointType::Bezier);
        self.append(control2.x, control2.y, PathPointType::Bezier);
        self.append(to.x, to.y, PathPointType::Bezier);
        self.set_current(to);
    }
}

/// `ComputeFTMatrix`: converts `matrix` (with optional synthetic italic skew
/// from `subst_font`) into a 16.16 fixed-point matrix for outlines of 64
/// pixels per em. `None` if a component is beyond 32 bits.
fn compute_ft_matrix(
    matrix: &Matrix,
    subst_font: Option<&SubstFont>,
    is_cid_font: bool,
    is_vertical: bool,
) -> Option<FixedMatrix> {
    const FT_MATRIX_SCALE: f32 = 65536.0 / 64.0;

    fn to_fixed(value: f32) -> Option<i64> {
        let value = value * FT_MATRIX_SCALE;
        // This is false for NaN.
        (-2147483648.0..2147483648.0)
            .contains(&value)
            .then_some(value as i64)
    }

    let xx = to_fixed(matrix.a)?;
    let mut xy = to_fixed(matrix.c)?;
    let mut yx = to_fixed(matrix.b)?;
    let yy = to_fixed(matrix.d)?;
    if let Some(subst_font) = subst_font {
        let skew = i64::from(subst_font.get_effective_skew(is_cid_font));
        if is_vertical {
            yx += yy * skew / 100;
        } else {
            xy -= xx * skew / 100;
        }
    }
    let in_range = |value: &i64| CheckedNumeric::<i32>::from_value(*value).is_valid();
    [xx, xy, yx, yy]
        .iter()
        .all(in_range)
        .then_some(FixedMatrix { xx, xy, yx, yy })
}

/// `CFX_Face`: a face of a font file. Dereferences to [`face::Face`], which
/// has the names, metrics, character maps and tables.
pub struct Face {
    face: face::Face,
    /// The cache for this face, if there is a font that uses it. The
    /// original looks it up in the font manager by the address of the face.
    glyph_cache: RefCell<Weak<GlyphCache>>,
    /// What the font mapper finds this face by, for as long as it is used.
    _cache_entry: Option<Rc<FontCacheEntry>>,
}

impl fmt::Debug for Face {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Face")
            .field("size", &self.face.get_data().len())
            .finish_non_exhaustive()
    }
}

impl Deref for Face {
    type Target = face::Face;

    fn deref(&self) -> &face::Face {
        &self.face
    }
}

impl Face {
    /// `kInvalidGlyphIndex`
    pub const INVALID_GLYPH_INDEX: u32 = u32::MAX;

    /// `CFX_Face::New`: opens face number `face_index` of a font file.
    /// `None` if it is not one that can be read.
    pub fn new(data: impl Into<FaceData>, face_index: u32) -> Option<Rc<Face>> {
        Self::open(None, data.into(), face_index)
    }

    /// `CFX_Face::New` with a cache entry.
    pub(crate) fn new_from_cache_entry(
        cache_entry: Rc<FontCacheEntry>,
        data: Rc<[u8]>,
        face_index: u32,
    ) -> Option<Rc<Face>> {
        Self::open(Some(cache_entry), data.into(), face_index)
    }

    fn open(
        cache_entry: Option<Rc<FontCacheEntry>>,
        data: FaceData,
        face_index: u32,
    ) -> Option<Rc<Face>> {
        // TODO(crbug.com/583538888): Remove this temporary size cap.
        const MAX_FREE_TYPE_FONT_SIZE: usize = 512 * 1024 * 1024;
        let face = face::Face::new(data, face_index, |name| {
            fontdata::fxft_unicode_from_adobe_name(name)
        })?;
        if face.get_data().len() > MAX_FREE_TYPE_FONT_SIZE {
            return None;
        }
        Some(Rc::new(Face {
            face,
            glyph_cache: RefCell::new(Weak::new()),
            _cache_entry: cache_entry,
        }))
    }

    /// `CFX_FontMgr::GetGlyphCache`: the cache that all fonts with this face
    /// share.
    pub fn get_glyph_cache(self: &Rc<Self>) -> Rc<GlyphCache> {
        if let Some(cache) = self.glyph_cache.borrow().upgrade() {
            return cache;
        }
        let new_cache = Rc::new(GlyphCache::new(self.clone()));
        *self.glyph_cache.borrow_mut() = Rc::downgrade(&new_cache);
        new_cache
    }

    /// `ParseGSUBTable`: `None` if the font has no 'GSUB' table.
    pub fn parse_gsub_table(&self) -> Option<CttGsubTable> {
        self.get_sfnt_table(make_tag(b"GSUB"))
            .filter(|table| !table.is_empty())
            .map(CttGsubTable::new)
    }

    /// `ParseNameTable`: `None` if the font has no 'name' table.
    pub fn parse_name_table(&self) -> Option<CttNameTable> {
        self.get_sfnt_table(make_tag(b"name"))
            .filter(|table| !table.is_empty())
            .map(CttNameTable::new)
    }

    /// `GetGlyphWidth`: the advance of a glyph in thousandths of an em.
    pub fn get_glyph_width(
        &self,
        glyph_index: u32,
        dest_width: i32,
        weight: i32,
        subst_font: Option<&SubstFont>,
    ) -> i32 {
        let is_generic = subst_font.is_some_and(|s| s.is_built_in_generic_font());
        self.face
            .get_glyph_width(glyph_index, dest_width, weight, is_generic)
    }

    /// `RenderGlyph`: the bitmap of a glyph under `matrix`, which takes ems
    /// to pixels with y going up. `None` for a glyph that cannot be loaded
    /// or has no pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn render_glyph(
        &self,
        glyph_index: u32,
        is_cid_font: bool,
        is_vertical: bool,
        matrix: &Matrix,
        dest_width: i32,
        anti_alias: FontAntiAliasingMode,
        subst_font: Option<&SubstFont>,
    ) -> Option<GlyphBitmap> {
        let ft_matrix = compute_ft_matrix(matrix, subst_font, is_cid_font, is_vertical)?;
        let mut embolden_level = 0;
        if let Some(subst_font) = subst_font {
            if subst_font.is_built_in_generic_font() {
                self.adjust_variation_params(glyph_index, dest_width, subst_font.get_weight());
            }
            embolden_level = subst_font.get_embolden_level_for_render(
                is_cid_font,
                ft_matrix.xx as i32,
                ft_matrix.xy as i32,
            )?;
        }

        let mut glyph = self.load_glyph_for_render(
            glyph_index,
            Some(&ft_matrix).filter(|matrix| is_matrix_applied(matrix)),
        )?;
        if embolden_level > 0 {
            // An outline that cannot be emboldened stays as it is.
            let _ = glyph.outline.embolden(i64::from(embolden_level));
        }
        Self::rasterize(glyph, anti_alias)
    }

    /// The glyph at 64 pixels per em. The instructions of the font are run
    /// if it has an sfnt around it; if they fail, the glyph is taken as it is
    /// designed.
    fn load_glyph_for_render(
        &self,
        glyph_index: u32,
        matrix: Option<&FixedMatrix>,
    ) -> Option<Glyph> {
        if !self.is_tt_ot() {
            return self.load_glyph_scaled(glyph_index, 64, 64, matrix);
        }
        self.load_glyph_hinted(glyph_index, 64, 64, matrix, true)
            .or_else(|| {
                // FreeType does not load the glyphs of a tricky font without
                // its instructions, but no longer minds their mistakes.
                if self.is_tricky() {
                    self.load_glyph_hinted(glyph_index, 64, 64, matrix, false)
                } else {
                    self.load_glyph_scaled(glyph_index, 64, 64, matrix)
                }
            })
    }

    fn rasterize(glyph: Glyph, anti_alias: FontAntiAliasingMode) -> Option<GlyphBitmap> {
        let glyph = render_glyph(glyph, anti_alias)?;
        let format = if anti_alias == FontAntiAliasingMode::Mono {
            DibFormat::Mask1bpp
        } else {
            DibFormat::Mask8bpp
        };
        let mut new_bitmap = DIBitmap::with_size(glyph.width, glyph.rows, format)?;
        new_bitmap.populate_from_span(&glyph.buffer, glyph.pitch);
        Some(GlyphBitmap::new(
            Point {
                x: glyph.left,
                y: glyph.top,
            },
            new_bitmap,
        ))
    }

    /// `LoadGlyphPath`: the outline of a glyph, for an em of 1. `None` for a
    /// glyph that cannot be loaded or has no outline.
    pub fn load_glyph_path(
        &self,
        glyph_index: u32,
        dest_width: i32,
        is_vertical: bool,
        subst_font: Option<&SubstFont>,
    ) -> Option<Path> {
        let mut skew = 0;
        let mut level = 0;
        if let Some(subst_font) = subst_font {
            skew = subst_font.get_skew();
            level = subst_font.get_embolden_level_for_load();
            if subst_font.is_built_in_generic_font() {
                self.adjust_variation_params(glyph_index, dest_width, subst_font.get_weight());
            }
        }
        let outline = self.load_glyph_outline(glyph_index, skew, is_vertical, i64::from(level))?;

        let mut params = OutlineParams {
            path: Path::new(),
            cur_x: 0,
            cur_y: 0,
        };
        // What an invalid outline has before its error is kept.
        let _ = outline.decompose(&mut params);
        if params.path.points().is_empty() {
            return None;
        }

        params.check_empty_contour();
        params.path.close_path();
        Some(params.path)
    }

    /// `GetFontStyle`: the style flags of a font, from its own data.
    pub fn get_font_style(&self) -> u32 {
        let mut style = 0;
        if self.is_bold() {
            style |= FONT_STYLE_FORCE_BOLD;
        }
        if self.is_italic() {
            style |= FONT_STYLE_ITALIC;
        }
        if self.is_fixed_width() {
            style |= FONT_STYLE_FIXED_PITCH;
        }

        if self
            .get_os2_code_page_range()
            .is_some_and(|range| range[0] & (1 << 31) != 0)
        {
            style |= FONT_STYLE_SYMBOLIC;
        }

        if let Some([2, serif]) = self.get_os2_panose()
            && ((serif > 1 && serif < 10) || serif > 13)
        {
            style |= FONT_STYLE_SERIF;
        }
        style
    }
}

#[cfg(test)]
#[path = "font_face_tests.rs"]
mod tests;
