// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_stockfontarray.cpp,
// cpdf_stockfontarray.h, cpdf_font.cpp (GetStockFont), cpdf_fontglobals.cpp
// (the stock fonts)

//! The standard fonts that are used without a font dictionary in the file.

use std::cell::RefCell;
use std::rc::Rc;

use fxge::FontMgr;
use fxge::font_standard::StandardFont;
use parser::{Dictionary, Name};

use crate::font::Font;
use crate::font_encoding::names;

/// `CPDF_StockFontArray`: the stock fonts of a document, each made once.
///
/// In PDFium `CPDF_FontGlobals` has one of these for each document, and
/// `Find`, `Set` and `Clear` to use it. Here the document's page data is to
/// keep it, and to replace it by a new one in `clear_stock_font`.
#[derive(Debug, Default)]
pub struct StockFontArray {
    stock_fonts: RefCell<[Option<Rc<Font>>; StandardFont::NUM_STANDARD_FONTS]>,
}

impl StockFontArray {
    /// `CPDF_StockFontArray()`
    pub fn new() -> Self {
        Self::default()
    }

    /// `CPDF_Font::GetStockFont`: the standard font with a name such as
    /// `Helvetica`, encoded as WinAnsi. `None` if the name is not one of a
    /// standard font. The font has no document.
    pub fn get_stock_font(&self, font_mgr: &Rc<FontMgr>, name: &[u8]) -> Option<Rc<Font>> {
        let font_id = StandardFont::get_standard_font_index(name)?;
        if let Some(font) = self.get_font(font_id) {
            return Some(font);
        }

        let dict = Dictionary::new();
        dict.set_for("Type", Name::new("Font"));
        dict.set_for("Subtype", Name::new("Type1"));
        dict.set_for("BaseFont", Name::new(font_id.get_canonical_font_name()));
        dict.set_for("Encoding", Name::new(names::WIN_ANSI_ENCODING));
        let font = Font::create(None, dict, font_mgr, None)?;
        self.set_font(font_id, Rc::clone(&font));
        Some(font)
    }

    /// `GetFont`
    pub fn get_font(&self, index: StandardFont) -> Option<Rc<Font>> {
        self.stock_fonts.borrow()[index as usize].clone()
    }

    /// `SetFont`
    pub fn set_font(&self, index: StandardFont, font: Rc<Font>) {
        self.stock_fonts.borrow_mut()[index as usize] = Some(font);
    }

    /// `CPDF_FontGlobals::Clear`
    pub fn clear(&self) {
        self.stock_fonts.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_fonts() {
        let font_mgr = Rc::new(FontMgr::new());
        let stock_fonts = StockFontArray::new();
        assert!(stock_fonts.get_stock_font(&font_mgr, b"Foo").is_none());

        let font = stock_fonts.get_stock_font(&font_mgr, b"Arial").unwrap();
        assert_eq!(*font.get_base_font_name(), "Helvetica");
        assert!(font.is_standard_font());
        assert!(!font.is_embedded());
        assert!(font.get_document().is_none());
        assert_eq!(font.get_char_width(b'A'.into()), 667);
        // The Euro sign in WinAnsiEncoding.
        assert_eq!(font.unicode_from_char_code(0x80), "\u{20ac}");
        assert_eq!(font.char_code_from_unicode(0x20ac), Some(0x80));

        let same = stock_fonts.get_stock_font(&font_mgr, b"Helvetica").unwrap();
        assert!(Rc::ptr_eq(&font, &same));
        assert!(stock_fonts.get_font(StandardFont::Helvetica).is_some());
        assert!(stock_fonts.get_font(StandardFont::Courier).is_none());

        stock_fonts.clear();
        assert!(stock_fonts.get_font(StandardFont::Helvetica).is_none());
        assert_eq!(font.get_char_width(b'A'.into()), 667);
    }

    #[test]
    fn all_stock_fonts() {
        let font_mgr = Rc::new(FontMgr::new());
        let stock_fonts = StockFontArray::new();
        for id in StandardFont::ALL {
            let name = id.get_canonical_font_name();
            let font = stock_fonts
                .get_stock_font(&font_mgr, name.as_bytes())
                .unwrap();
            assert_eq!(*font.get_base_font_name(), name);
            assert!(font.has_face(), "{name}");
            assert_ne!(font.get_char_width(b'a'.into()), 0, "{name}");
            assert!(font.get_type_ascent() > 0, "{name}");
            assert!(font.get_type_descent() < 0, "{name}");
        }
    }
}
