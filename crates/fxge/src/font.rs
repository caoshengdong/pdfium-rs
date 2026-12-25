// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/cfx_font.cpp, cfx_font.h

//! A font: a face, and how to change it if it stands for another font.

use std::cell::RefCell;
use std::rc::Rc;

use face::FaceData;
use fxcrt::codepage::{Charset, CodePage};
use fxcrt::{ByteString, Matrix, Rect};

use crate::font_face::Face;
use crate::font_glyph_bitmap::GlyphBitmap;
use crate::font_glyph_cache::GlyphCache;
use crate::font_gsub_table::CttGsubTable;
use crate::font_mgr::FontMgr;
use crate::font_subst::SubstFont;
use crate::font_util::{CharCodeAndIndex, FontAntiAliasingMode, normalize_font_metric};
use crate::path::Path;

/// `CFX_Font::CharsetFontMap`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CharsetFontMap {
    pub charset: Charset,
    /// Name of default font to use with that charset.
    pub fontname: &'static str,
}

/// `CFX_Font::FontType`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontType {
    #[default]
    Unknown,
    /// `kCIDTrueType`
    CidTrueType,
}

const DEFAULT_TTF_MAP: [CharsetFontMap; 8] = {
    const fn entry(charset: Charset, fontname: &'static str) -> CharsetFontMap {
        CharsetFontMap { charset, fontname }
    }
    [
        entry(Charset::Ansi, Font::DEFAULT_ANSI_FONT_NAME),
        entry(Charset::ChineseSimplified, "SimSun"),
        entry(Charset::ChineseTraditional, "MingLiU"),
        entry(Charset::ShiftJis, "MS Gothic"),
        entry(Charset::Hangul, "Batang"),
        entry(Charset::MsWinCyrillic, "Arial"),
        entry(Charset::MsWinEasternEuropean, "Arial"),
        entry(Charset::MsWinArabic, "Arial"),
    ]
};

fn should_append_style(style: &ByteString) -> bool {
    !style.is_empty() && *style != "Regular"
}

/// `CFX_Font`
#[derive(Debug, Default)]
pub struct Font {
    face: Option<Rc<Face>>,
    glyph_cache: RefCell<Option<Rc<GlyphCache>>>,
    subst_font: Option<Box<SubstFont>>,
    font_type: FontType,
    object_tag: u64,
    vertical: bool,
}

impl Font {
    /// `kUntitledFontName`: used when the font name is empty.
    pub const UNTITLED_FONT_NAME: &'static str = "Untitled";
    /// `kDefaultAnsiFontName`
    pub const DEFAULT_ANSI_FONT_NAME: &'static str = "Helvetica";
    /// `kUniversalDefaultFontName`
    pub const UNIVERSAL_DEFAULT_FONT_NAME: &'static str = "Arial Unicode MS";

    /// `GetDefaultTTFMapSpan`
    pub fn get_default_ttf_map() -> &'static [CharsetFontMap] {
        &DEFAULT_TTF_MAP
    }

    /// `GetDefaultFontNameByCharset`
    pub fn get_default_font_name_by_charset(charset: Charset) -> ByteString {
        ByteString::from(
            DEFAULT_TTF_MAP
                .iter()
                .find(|entry| entry.charset == charset)
                .map_or(Self::UNIVERSAL_DEFAULT_FONT_NAME, |entry| entry.fontname),
        )
    }

    /// `GetCharSetFromUnicode`
    pub fn get_char_set_from_unicode(word: u16) -> Charset {
        match word {
            // to avoid CJK Font to show ASCII
            0..0x7F => Charset::Ansi,
            // find new charset
            0x4E00..=0x9FA5 | 0xE7C7..=0xE7F3 | 0x3000..=0x303F | 0x2000..=0x206F => {
                Charset::ChineseSimplified
            }
            0x3040..=0x309F | 0x30A0..=0x30FF | 0x31F0..=0x31FF | 0xFF00..=0xFFEF => {
                Charset::ShiftJis
            }
            0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F => Charset::Hangul,
            0x0E00..=0x0E7F => Charset::Thai,
            0x0370..=0x03FF | 0x1F00..=0x1FFF => Charset::MsWinGreek,
            0x0600..=0x06FF | 0xFB50..=0xFEFC => Charset::MsWinArabic,
            0x0590..=0x05FF => Charset::MsWinHebrew,
            0x0400..=0x04FF => Charset::MsWinCyrillic,
            0x0100..=0x024F => Charset::MsWinEasternEuropean,
            0x1E00..=0x1EFF => Charset::MsWinVietnamese,
            _ => Charset::Ansi,
        }
    }

    /// `CFX_Font()`: a font without a face.
    pub fn new() -> Self {
        Self::default()
    }

    /// `LoadFaceZeroFromSpan`: opens the first face of a font file, of which
    /// the font keeps a copy.
    pub fn load_face_zero_from_span(
        &mut self,
        src_span: &[u8],
        force_vertical: bool,
        object_tag: u64,
    ) -> bool {
        self.vertical = force_vertical;
        self.load_face_from_data(src_span.to_vec(), 0, object_tag)
    }

    /// `LoadFaceFromSpanStream`: opens a face of a font file. Pass an
    /// `Rc<[u8]>` to share the bytes.
    pub fn load_face_from_data(
        &mut self,
        data: impl Into<FaceData>,
        face_index: u32,
        object_tag: u64,
    ) -> bool {
        self.object_tag = object_tag;
        // The original keeps the cache of an earlier face; no font is loaded
        // twice there.
        self.clear_glyph_cache();
        self.face = Face::new(data, face_index);
        self.face.is_some()
    }

    /// `LoadSubstFace`: finds a font for a name and style. `font_mgr` is
    /// the global font manager in the original.
    #[allow(clippy::too_many_arguments)]
    pub fn load_subst_face(
        &mut self,
        font_mgr: &FontMgr,
        face_name: &ByteString,
        is_true_type: bool,
        flags: u32,
        weight: i32,
        italic_angle: i32,
        code_page: CodePage,
        is_vertical: bool,
    ) {
        self.vertical = is_vertical;
        self.object_tag = 0;
        self.clear_glyph_cache();
        let mut subst_font = Box::new(SubstFont::new());
        self.face = font_mgr.get_builtin_mapper().find_subst_face(
            face_name,
            is_true_type,
            flags,
            weight,
            italic_angle,
            code_page,
            &mut subst_font,
        );
        self.subst_font = Some(subst_font);
    }

    /// `GetFace`
    pub fn get_face(&self) -> Option<&Rc<Face>> {
        self.face.as_ref()
    }

    /// `HasFace`
    pub fn has_face(&self) -> bool {
        self.face.is_some()
    }

    /// `GetSubstFont`
    pub fn get_subst_font(&self) -> Option<&SubstFont> {
        self.subst_font.as_deref()
    }

    /// `GetSubstFont` to change it.
    pub fn get_subst_font_mut(&mut self) -> Option<&mut SubstFont> {
        self.subst_font.as_deref_mut()
    }

    /// `SetSubstFont`
    pub fn set_subst_font(&mut self, subst_font: Option<SubstFont>) {
        self.subst_font = subst_font.map(Box::new);
    }

    /// `SetFaceFromFont`
    pub fn set_face_from_font(&mut self, that: &Font) {
        self.clear_glyph_cache();
        self.object_tag = 0;
        self.face = that.face.clone();
    }

    /// `GetSubstFontItalicAngle`
    pub fn get_subst_font_italic_angle(&self) -> i32 {
        self.subst_font
            .as_ref()
            .map_or(0, |subst_font| subst_font.get_italic_angle())
    }

    /// `GetCharCodesAndIndices`
    pub fn get_char_codes_and_indices(&self, max_char: u32) -> Vec<CharCodeAndIndex> {
        self.face
            .as_ref()
            .map(|face| face.get_char_codes_and_indices(max_char))
            .unwrap_or_default()
    }

    /// `LoadGlyphBitmap`: a glyph under `matrix`, which takes ems to pixels
    /// with y going up.
    pub fn load_glyph_bitmap(
        &self,
        glyph_index: u32,
        is_cid_font: bool,
        matrix: &Matrix,
        dest_width: i32,
        anti_alias: FontAntiAliasingMode,
    ) -> Option<Rc<GlyphBitmap>> {
        self.get_or_create_glyph_cache()?.load_glyph_bitmap(
            self,
            glyph_index,
            is_cid_font,
            matrix,
            dest_width,
            anti_alias,
        )
    }

    /// `LoadGlyphPath`: the outline of a glyph, for an em of 1.
    pub fn load_glyph_path(&self, glyph_index: u32, dest_width: i32) -> Option<Rc<Path>> {
        self.get_or_create_glyph_cache()?
            .load_glyph_path(self, glyph_index, dest_width)
    }

    /// `HasAnyGlyphs`
    pub fn has_any_glyphs(&self) -> bool {
        self.face
            .as_ref()
            .is_some_and(|face| face.get_glyph_count() > 0)
    }

    /// `GetCharIndex`
    pub fn get_char_index(&self, code: u32) -> u32 {
        self.face
            .as_ref()
            .map_or(0, |face| face.get_char_index(code))
    }

    /// `GetNameIndex`
    pub fn get_name_index(&self, name: &[u8]) -> u32 {
        self.face
            .as_ref()
            .map_or(0, |face| face.get_name_index(name))
    }

    /// `GetGlyphWidth(glyph_index)`
    pub fn get_glyph_width(&self, glyph_index: u32) -> i32 {
        self.get_glyph_width_for(glyph_index, 0, 0)
    }

    /// `GetGlyphWidth(glyph_index, dest_width, weight)`
    pub fn get_glyph_width_for(&self, glyph_index: u32, dest_width: i32, weight: i32) -> i32 {
        self.get_or_create_glyph_cache().map_or(0, |cache| {
            cache.get_glyph_width(self, glyph_index, dest_width, weight)
        })
    }

    /// `GetGlyphWidthImpl`
    pub(crate) fn get_glyph_width_impl(
        &self,
        glyph_index: u32,
        dest_width: i32,
        weight: i32,
    ) -> i32 {
        self.face.as_ref().map_or(0, |face| {
            face.get_glyph_width(glyph_index, dest_width, weight, self.get_subst_font())
        })
    }

    /// `GetAscent`
    pub fn get_ascent(&self) -> i32 {
        self.face.as_ref().map_or(0, |face| {
            normalize_font_metric(i64::from(face.get_ascender()), face.get_units_per_em())
        })
    }

    /// `GetDescent`
    pub fn get_descent(&self) -> i32 {
        self.face.as_ref().map_or(0, |face| {
            normalize_font_metric(i64::from(face.get_descender()), face.get_units_per_em())
        })
    }

    /// `GetGlyphBBox`
    pub fn get_glyph_bbox(&self, glyph_index: u32) -> Option<Rect> {
        self.face.as_ref()?.get_font_glyph_bbox(glyph_index)
    }

    /// `GetCharBBox`. The original also takes the character, which only its
    /// other font library uses.
    pub fn get_char_bbox(&self, glyph_index: u32) -> Option<Rect> {
        Some(self.face.as_ref()?.get_char_bbox(glyph_index))
    }

    /// `IsItalic`
    pub fn is_italic(&self) -> bool {
        let Some(face) = &self.face else {
            return false;
        };
        if face.is_italic() {
            return true;
        }

        let mut str = face.get_style_name();
        str.make_lower();
        str.contains("italic")
    }

    /// `IsBold`
    pub fn is_bold(&self) -> bool {
        self.face.as_ref().is_some_and(|face| face.is_bold())
    }

    /// `IsFixedWidth`
    pub fn is_fixed_width(&self) -> bool {
        self.face.as_ref().is_some_and(|face| face.is_fixed_width())
    }

    /// `IsVertical`
    pub fn is_vertical(&self) -> bool {
        self.vertical
    }

    /// `GetPsName`
    pub fn get_ps_name(&self) -> ByteString {
        let Some(face) = &self.face else {
            return ByteString::new();
        };
        let ps_name = face.get_postscript_name();
        if ps_name.is_empty() {
            return ByteString::from(Self::UNTITLED_FONT_NAME);
        }
        ps_name
    }

    /// `GetFamilyName`
    pub fn get_family_name(&self) -> ByteString {
        match (&self.face, &self.subst_font) {
            (Some(face), _) => face.get_family_name(),
            (None, Some(subst_font)) => subst_font.get_family().clone(),
            (None, None) => ByteString::new(),
        }
    }

    fn get_family_name_or_untitled(&self) -> ByteString {
        let facename = self.get_family_name();
        if facename.is_empty() {
            return ByteString::from(Self::UNTITLED_FONT_NAME);
        }
        facename
    }

    /// `GetBaseFontName`
    pub fn get_base_font_name(&self) -> ByteString {
        let psname = self.get_ps_name();
        if !psname.is_empty() && psname != Self::UNTITLED_FONT_NAME {
            return psname;
        }
        if let Some(face) = &self.face {
            let style = face.get_style_name();
            let mut facename = self.get_family_name_or_untitled();
            if self.is_tt_font() {
                facename.remove(b' ');
            }
            if should_append_style(&style) {
                facename += if self.is_tt_font() { "," } else { " " };
                facename += style;
            }
            return facename;
        }
        self.subst_font
            .as_ref()
            .map(|subst_font| subst_font.get_family().clone())
            .unwrap_or_default()
    }

    /// `IsTTFont`
    pub fn is_tt_font(&self) -> bool {
        self.face.as_ref().is_some_and(|face| face.is_tt_ot())
    }

    /// `ParseGSUBTable`
    pub fn parse_gsub_table(&self) -> Option<CttGsubTable> {
        self.face.as_ref()?.parse_gsub_table()
    }

    /// `GetRawBBox`: raw bounding box.
    pub fn get_raw_bbox(&self) -> Option<Rect> {
        Some(self.face.as_ref()?.get_bbox())
    }

    /// `GetBBox`: bounding box adjusted for font units.
    pub fn get_bbox(&self) -> Option<Rect> {
        let bbox = self.get_raw_bbox()?;
        let em = i32::from(self.face.as_ref()?.get_units_per_em());
        if em == 0 {
            return Some(bbox);
        }
        // Casts from floating point numbers saturate.
        let scale = |value: i32| (value as f32 * 1000.0 / em as f32) as i32;
        Some(Rect {
            left: scale(bbox.left),
            top: scale(bbox.top),
            right: scale(bbox.right),
            bottom: scale(bbox.bottom),
        })
    }

    /// `GetFontType`
    pub fn get_font_type(&self) -> FontType {
        self.font_type
    }

    /// `SetFontType`
    pub fn set_font_type(&mut self, font_type: FontType) {
        self.font_type = font_type;
    }

    /// `GetObjectTag`
    pub fn get_object_tag(&self) -> u64 {
        self.object_tag
    }

    /// `GetFontSpan`: the font file.
    pub fn get_font_span(&self) -> &[u8] {
        self.face.as_ref().map_or(&[], |face| face.get_data())
    }

    /// `LoadGlyphPathImpl`
    pub(crate) fn load_glyph_path_impl(&self, glyph_index: u32, dest_width: i32) -> Option<Path> {
        self.face.as_ref()?.load_glyph_path(
            glyph_index,
            dest_width,
            self.vertical,
            self.get_subst_font(),
        )
    }

    /// `GetOrCreateGlyphCache`. The original also makes one for a font
    /// without a face, which finds nothing.
    fn get_or_create_glyph_cache(&self) -> Option<Rc<GlyphCache>> {
        let face = self.face.as_ref()?;
        Some(
            self.glyph_cache
                .borrow_mut()
                .get_or_insert_with(|| face.get_glyph_cache())
                .clone(),
        )
    }

    fn clear_glyph_cache(&mut self) {
        self.glyph_cache.take();
    }
}

#[cfg(test)]
#[path = "font_tests.rs"]
mod tests;
