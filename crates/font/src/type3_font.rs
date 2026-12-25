// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_type3font.cpp, cpdf_type3font.h

//! Type 3 fonts, whose glyphs are drawn by content streams.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use fxcrt::system::fxsys_roundf;
use fxcrt::{FloatRect, Matrix, Rect};
use fxge::Face;
use parser::{Dictionary, to_stream};

use crate::font::{FontBase, FontImpl, FormFactoryIface, check_font_metrics, get_adobe_char_name};
use crate::font_encoding::PdfFontEncoding;
use crate::simple_font::{INTERNAL_TABLE_SIZE, SimpleFont};
use crate::type3_char::Type3Char;

/// `kMaxType3FormLevel`
const MAX_TYPE3_FORM_LEVEL: i32 = 4;

/// `CPDF_Type3Font`
pub struct Type3Font {
    simple: SimpleFont,
    /// `char_loading_depth_`: the depth char loading is in, to avoid
    /// recursive calling [`load_char`](Self::load_char).
    char_loading_depth: Cell<i32>,
    font_matrix: Matrix,
    form_factory: Option<Rc<dyn FormFactoryIface>>,
    char_procs: Option<Rc<Dictionary>>,
    page_resources: RefCell<Option<Rc<Dictionary>>>,
    font_resources: Option<Rc<Dictionary>>,
    /// `cache_map_`
    cache_map: RefCell<BTreeMap<u32, Rc<Type3Char>>>,
    /// `char_width_l_`
    char_width_l: [i32; INTERNAL_TABLE_SIZE],
}

impl Type3Font {
    /// `CPDF_Type3Font::Load`
    pub(crate) fn load(base: FontBase, form_factory: Option<Rc<dyn FormFactoryIface>>) -> Self {
        let mut simple = SimpleFont::new(base);
        let font_dict = Rc::clone(&simple.base.font_dict);
        let mut font_matrix = Matrix::default();
        let mut xscale = 1.0;
        let mut yscale = 1.0;
        if let Some(matrix) = font_dict.get_array_for("FontMatrix") {
            font_matrix = matrix.get_matrix();
            xscale = font_matrix.a;
            yscale = font_matrix.d;
        }

        if let Some(bbox) = font_dict.get_array_for("FontBBox") {
            let mut rect = FloatRect::new(
                bbox.get_float_at(0) * xscale,
                bbox.get_float_at(1) * yscale,
                bbox.get_float_at(2) * xscale,
                bbox.get_float_at(3) * yscale,
            );
            Type3Char::text_unit_rect_to_glyph_unit_rect(&mut rect);
            simple.base.font_bbox.set(rect.to_fx_rect());
        }

        let mut char_width_l = [0; INTERNAL_TABLE_SIZE];
        let start_char = font_dict.get_integer_for("FirstChar");
        if let Ok(start_char) = usize::try_from(start_char)
            && let Some(widths) = char_width_l.get_mut(start_char..)
            && let Some(width_array) = font_dict.get_array_for("Widths")
        {
            for (i, width) in widths.iter_mut().enumerate().take(width_array.size()) {
                *width = fxsys_roundf(Type3Char::text_unit_to_glyph_unit(
                    width_array.get_float_at(i) * xscale,
                ));
            }
        }
        if font_dict.get_direct_object_for("Encoding").is_some() {
            simple.load_pdf_encoding(false, false);
        }
        Type3Font {
            simple,
            char_loading_depth: Cell::new(0),
            font_matrix,
            form_factory,
            char_procs: font_dict.get_dict_for("CharProcs"),
            page_resources: RefCell::new(None),
            font_resources: font_dict.get_dict_for("Resources"),
            cache_map: RefCell::default(),
            char_width_l,
        }
    }

    /// `CPDF_Type3Font::WillBeDestroyed`
    pub(crate) fn will_be_destroyed(&self) {
        let chars: Vec<_> = self.cache_map.borrow().values().cloned().collect();
        for type3_char in chars {
            type3_char.will_be_destroyed();
        }
    }

    /// `SetPageResources`: the resources that the glyphs use if the font has
    /// none of its own: those of the page or form that uses the font.
    pub fn set_page_resources(&self, resources: Option<Rc<Dictionary>>) {
        *self.page_resources.borrow_mut() = resources;
    }

    /// `CheckType3FontMetrics`: works out the ascent and the descent, and
    /// the bounding box if the font has none, which loads all glyphs. To be
    /// called when the font is selected, after
    /// [`set_page_resources`](Self::set_page_resources).
    pub fn check_type3_font_metrics(&self) {
        check_font_metrics(self);
    }

    /// `GetFontMatrix`
    pub fn get_font_matrix(&self) -> Matrix {
        self.font_matrix
    }

    /// `GetEncoding`
    pub fn get_encoding(&self) -> &PdfFontEncoding {
        &self.simple.encoding
    }

    /// `CPDF_Type3Font::LoadChar`: the glyph of a character code, which is
    /// loaded once. `None` if the font has no procedure for it, or if glyphs
    /// use glyphs of this font to a depth of four.
    pub fn load_char(&self, charcode: u32) -> Option<Rc<Type3Char>> {
        if self.char_loading_depth.get() >= MAX_TYPE3_FORM_LEVEL {
            return None;
        }

        if let Some(cached_char) = self.cache_map.borrow().get(&charcode) {
            return Some(Rc::clone(cached_char));
        }

        let name =
            get_adobe_char_name(self.simple.base_encoding, &self.simple.char_names, charcode)?;
        let stream = to_stream(self.char_procs.as_ref()?.get_direct_object_for(name))?;

        let resources = self
            .font_resources
            .clone()
            .or_else(|| self.page_resources.borrow().clone());
        let mut form = self.form_factory.as_ref()?.create_form(
            &self.simple.base.document.upgrade()?,
            resources,
            stream,
        );

        let new_char = Rc::new(Type3Char::new());

        // This can trigger recursion into this method. The content of
        // `cache_map` can change as a result. Thus after it returns, check
        // the cache again for a cache hit.
        let depth = self.char_loading_depth.get();
        self.char_loading_depth.set(depth + 1);
        form.parse_content_for_type3_char(&new_char);
        self.char_loading_depth.set(depth);
        if let Some(cached_char) = self.cache_map.borrow().get(&charcode) {
            return Some(Rc::clone(cached_char));
        }

        new_char.transform(&*form, &self.font_matrix);
        if form.has_page_objects() {
            new_char.set_form(Rc::from(form));
        }

        self.cache_map
            .borrow_mut()
            .insert(charcode, Rc::clone(&new_char));
        Some(new_char)
    }
}

impl FontImpl for Type3Font {
    fn base(&self) -> &FontBase {
        &self.simple.base
    }

    fn is_embedded(&self) -> bool {
        true
    }

    fn is_unicode_compatible(&self) -> bool {
        self.simple.is_unicode_compatible()
    }

    /// `CPDF_SimpleFont::GlyphFromCharCode`
    fn glyph_from_char_code(&self, _charcode: u32) -> (u32, bool) {
        (Face::INVALID_GLYPH_INDEX, false)
    }

    fn unicode_from_char_code(&self, charcode: u32) -> Vec<u32> {
        self.simple.unicode_from_char_code(charcode)
    }

    fn char_code_from_unicode(&self, unicode: u32) -> Option<u32> {
        self.simple.char_code_from_unicode(unicode)
    }

    /// `CPDF_Type3Font::GetCharWidth`
    fn get_char_width(&self, charcode: u32) -> i32 {
        let charcode = if charcode as usize >= INTERNAL_TABLE_SIZE {
            0
        } else {
            charcode
        };

        match self.char_width_l[charcode as usize] {
            0 => self
                .load_char(charcode)
                .map_or(0, |type3_char| type3_char.width()),
            width => width,
        }
    }

    /// `CPDF_Type3Font::GetCharBBox`
    fn get_char_bbox(&self, charcode: u32) -> Rect {
        self.load_char(charcode)
            .map_or(Rect::default(), |type3_char| type3_char.bbox())
    }
}

#[cfg(test)]
#[path = "type3_font_tests.rs"]
mod tests;
