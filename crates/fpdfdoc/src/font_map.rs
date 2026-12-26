// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpvt_fontmap.cpp, cpvt_fontmap.h,
// parts of cpdf_interactiveform.cpp and cpvt_variabletext.cpp

//! The fonts of text in an appearance that is generated: that of the
//! default appearance, and one of the form for characters it does not have.

use std::cell::OnceCell;
use std::rc::Rc;

use font::{Font, FontEncoding, PdfFontEncoding};
use fxcrt::ByteString;
use fxcrt::codepage::Charset;
use page::docpagedata::DocPageData;
use parser::utility::{pdf_name_encode, validate_dict_type, validate_font_resource_dict};
use parser::{Dictionary, Document, PdfString, Reference};

use crate::variable_text::Provider;

/// `CFX_Font::kDefaultAnsiFontName`
pub(crate) const DEFAULT_ANSI_FONT_NAME: &str = "Helvetica";

/// `CPDF_InteractiveForm::InitAcroFormDict`: gives a document without a
/// form an empty one, with a font.
pub(crate) fn init_acro_form_dict(document: &Document) -> Option<Rc<Dictionary>> {
    let root = document.get_root()?;
    let form_dict = Dictionary::new();
    let objnum = document.add_indirect_object(&form_dict);
    root.set_for("AcroForm", Reference::new(Some(document.holder()), objnum));

    // `AddStandardFont`
    let encoding = PdfFontEncoding::new(FontEncoding::WinAnsi);
    let font = DocPageData::from_document(document)
        .and_then(|data| data.add_standard_font(DEFAULT_ANSI_FONT_NAME, Some(&encoding)));
    let mut default_appearance = ByteString::from("0 g");
    if let Some(font) = font {
        // `AddFont`. The first four letters of its name are free in a
        // dictionary that is new (`GenerateNewFontResourceName`).
        let mut name_tag = font.get_base_font_name().clone();
        name_tag.remove(b' ');
        let name_tag = name_tag.first(4);
        form_dict
            .get_or_create_dict_for("DR")
            .get_or_create_dict_for("Font")
            .set_for(
                &name_tag,
                Reference::new(Some(document.holder()), font.get_font_dict_obj_num()),
            );
        default_appearance = ByteString::from("/") + pdf_name_encode(&name_tag) + " 12 Tf 0 g";
    }
    form_dict.set_for("DA", PdfString::new(default_appearance));
    Some(form_dict)
}

/// `CPDF_InteractiveForm::AddNativeInteractiveFormFont`: the first font of
/// the form that is replaced by one for Latin text, and its name.
///
/// PDFium has a charset of the system here, and a font of the system for
/// it, on Windows only. Elsewhere it is always `FX_Charset::kANSI`, and the
/// form's own fonts are all there is.
fn add_native_interactive_form_font(document: &Document) -> Option<(Rc<Font>, ByteString)> {
    let form_dict = match document.get_root()?.get_dict_for("AcroForm") {
        Some(form_dict) => form_dict,
        None => init_acro_form_dict(document)?,
    };

    // `GetNativeFont`
    let font_dict = form_dict.get_dict_for("DR")?.get_dict_for("Font");
    if !validate_font_resource_dict(font_dict.as_deref()) {
        return None;
    }
    let page_data = DocPageData::from_document(document)?;
    font_dict?.entries().into_iter().find_map(|(key, object)| {
        let object = object.get_direct()?;
        let element = object.as_dictionary()?;
        if !validate_dict_type(Some(element), b"Font") {
            return None;
        }
        let font = page_data.get_font(element)?;
        (font.get_subst_font_charset() == Some(Charset::Ansi)).then_some((font, key))
    })
}

/// `CPVT_FontMap`: font 0 is that of the default appearance, font 1 the
/// other one. It is the `CPVT_VariableText::Provider` too, which in PDFium
/// is an object of its own.
pub struct FontMap<'a> {
    document: Option<&'a Document>,
    res_dict: Option<Rc<Dictionary>>,
    def_font: Rc<Font>,
    def_font_alias: ByteString,
    /// PDFium looks again each time if there is none. That finds nothing
    /// either.
    sys_font: OnceCell<Option<(Rc<Font>, ByteString)>>,
}

impl<'a> FontMap<'a> {
    /// `res_dict` are the resources that font 1 is added to. Without them
    /// there is no font 1.
    pub fn new(
        document: Option<&'a Document>,
        res_dict: Option<Rc<Dictionary>>,
        def_font: Rc<Font>,
        def_font_alias: ByteString,
    ) -> Self {
        FontMap {
            document,
            res_dict,
            def_font,
            def_font_alias,
            sys_font: OnceCell::new(),
        }
    }

    /// `SetupAnnotSysPDFFont`
    fn setup_annot_sys_pdf_font(&self) -> Option<(Rc<Font>, ByteString)> {
        let document = self.document?;
        let res_dict = self.res_dict.as_ref()?;
        let (font, alias) = add_native_interactive_form_font(document)?;
        let font_list = res_dict.get_dict_for("Font");
        if validate_font_resource_dict(font_list.as_deref())
            && let Some(font_list) = font_list
            && !font_list.key_exist(&alias)
        {
            font_list.set_for(
                &alias,
                Reference::new(Some(document.holder()), font.get_font_dict_obj_num()),
            );
        }
        Some((font, alias))
    }

    fn get_sys_font(&self) -> Option<&(Rc<Font>, ByteString)> {
        self.sys_font
            .get_or_init(|| self.setup_annot_sys_pdf_font())
            .as_ref()
    }

    /// `GetPDFFont`
    pub fn get_pdf_font(&self, font_index: i32) -> Option<&Rc<Font>> {
        match font_index {
            0 => Some(&self.def_font),
            1 => self.get_sys_font().map(|(font, _)| font),
            _ => None,
        }
    }

    /// `GetPDFFontAlias`: the name of a font in the resources; empty if
    /// there is none.
    pub fn get_pdf_font_alias(&self, font_index: i32) -> ByteString {
        match font_index {
            0 => self.def_font_alias.clone(),
            1 => self
                .get_sys_font()
                .map(|(_, alias)| alias.clone())
                .unwrap_or_default(),
            _ => ByteString::default(),
        }
    }
}

impl Provider for FontMap<'_> {
    fn get_char_width(&self, font_index: i32, word: u16) -> i32 {
        self.get_pdf_font(font_index)
            .and_then(|font| {
                let charcode = font.char_code_from_unicode(u32::from(word))?;
                Some(font.get_char_width(charcode))
            })
            .unwrap_or(0)
    }

    fn get_type_ascent(&self, font_index: i32) -> i32 {
        self.get_pdf_font(font_index)
            .map_or(0, |font| font.get_type_ascent())
    }

    fn get_type_descent(&self, font_index: i32) -> i32 {
        self.get_pdf_font(font_index)
            .map_or(0, |font| font.get_type_descent())
    }

    fn get_word_font_index(&self, word: u16) -> i32 {
        let has_word = |font_index: &i32| {
            self.get_pdf_font(*font_index)
                .is_some_and(|font| font.char_code_from_unicode(u32::from(word)).is_some())
        };
        [0, 1].into_iter().find(has_word).unwrap_or(-1)
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfdoc/cpvt_fontmap_unittest.cpp

    use super::*;

    fn document() -> Rc<Document> {
        let document = Document::new(None, Some(DocPageData::new()));
        document.set_root_for_testing(Some(Dictionary::new()));
        document
    }

    fn default_font(document: &Document) -> Rc<Font> {
        DocPageData::from_document(document)
            .unwrap()
            .get_stock_font(DEFAULT_ANSI_FONT_NAME)
            .unwrap()
    }

    #[test]
    fn cpvt_font_map_test_default_font_and_bounds() {
        let document = document();
        let font = default_font(&document);
        let font_map = FontMap::new(Some(&document), None, Rc::clone(&font), "Helvetica".into());
        assert!(Rc::ptr_eq(font_map.get_pdf_font(0).unwrap(), &font));
        assert_eq!(font_map.get_pdf_font_alias(0), "Helvetica");
        for index in [-1, 2] {
            assert!(font_map.get_pdf_font(index).is_none());
            assert!(font_map.get_pdf_font_alias(index).is_empty());
        }
    }

    #[test]
    fn cpvt_font_map_test_null_document_sys_font() {
        let font = default_font(&document());
        let font_map = FontMap::new(None, Some(Dictionary::new()), font, "Helvetica".into());
        assert!(font_map.get_pdf_font(1).is_none());
        assert!(font_map.get_pdf_font_alias(1).is_empty());
    }

    #[test]
    fn cpvt_font_map_test_null_res_dict_sys_font() {
        let document = document();
        let font = default_font(&document);
        let font_map = FontMap::new(Some(&document), None, font, "Helvetica".into());
        assert!(font_map.get_pdf_font(1).is_none());
        assert!(font_map.get_pdf_font_alias(1).is_empty());
    }

    #[test]
    fn cpvt_font_map_test_valid_res_dict_sys_font() {
        let document = document();
        let res_dict = Dictionary::new();
        let font_list = res_dict.get_or_create_dict_for("Font");
        let font = default_font(&document);
        let font_map = FontMap::new(Some(&document), Some(res_dict), font, "Helvetica".into());
        let sys_font = font_map.get_pdf_font(1).map(Rc::clone);
        let sys_alias = font_map.get_pdf_font_alias(1);
        if let Some(sys_font) = sys_font {
            assert!(!sys_alias.is_empty());
            assert!(font_list.key_exist(&sys_alias));
            // Repeated calls give the same font and alias.
            assert!(Rc::ptr_eq(font_map.get_pdf_font(1).unwrap(), &sys_font));
            assert_eq!(font_map.get_pdf_font_alias(1), sys_alias);
        } else {
            assert!(sys_alias.is_empty());
        }
    }

    #[test]
    fn a_new_form_has_a_font() {
        let document = document();
        let form_dict = init_acro_form_dict(&document).unwrap();
        let root = document.get_root().unwrap();
        assert!(Rc::ptr_eq(
            &root.get_dict_for("AcroForm").unwrap(),
            &form_dict
        ));
        assert_eq!(form_dict.get_byte_string_for("DA"), "/Helv 12 Tf 0 g");
        let fonts = form_dict.get_dict_for("DR").unwrap().get_dict_for("Font");
        let font = fonts.unwrap().get_dict_for("Helv").unwrap();
        assert_eq!(font.get_byte_string_for("BaseFont"), "Helvetica");
    }
}
