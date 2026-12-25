// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_form.cpp, cpdf_form.h

//! `CPDF_Form`: a form XObject, a glyph of a Type 3 font or the tile of a
//! pattern: a content stream with a dictionary.

use std::collections::BTreeSet;
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

use font::{FormFactoryIface, FormIface, Type3Char};
use fxcrt::{FloatRect, Matrix};
use fxge::dib::DIBitmap;
use parser::{Dictionary, Document, Stream};

use crate::allstates::AllStates;
use crate::contentparser;
use crate::pageobjectholder::{PageObjectHolder, ParseState};
use crate::util::{std_max, std_min};

/// `CPDF_Form::RecursionState`: what the parsers of nested forms share.
#[derive(Debug, Default)]
pub struct RecursionState {
    /// The addresses of the data that is being parsed.
    pub(crate) parsed_set: BTreeSet<usize>,
    /// How much work the forms were: the bytes of their data, and
    /// [`COST_OF_NESTED_FORM`](Self::COST_OF_NESTED_FORM) for each form
    /// inside of a form.
    ///
    /// PDFium does not count this. Forms that show others that show others
    /// can make it work without an end: ten forms, each of which shows the
    /// next ten times, are 10^10.
    cost: usize,
}

impl RecursionState {
    /// The limit of [`cost`](Self::cost). Forms after that are empty. This
    /// is not in PDFium.
    const MAX_COST: usize = 128 << 20;
    const COST_OF_NESTED_FORM: usize = 1024;

    /// Counts a form with this much data. False if it is to stay empty.
    pub(crate) fn add_form(&mut self, data_len: usize) -> bool {
        // The set has the data of the page, or of the form that was parsed
        // on its own, while its forms are parsed.
        if self.parsed_set.len() > 1 {
            self.cost = self.cost.saturating_add(Self::COST_OF_NESTED_FORM);
        }
        self.cost = self.cost.saturating_add(data_len);
        self.cost <= Self::MAX_COST
    }
}

/// `CPDF_Form`. It dereferences to its [`PageObjectHolder`].
#[derive(Debug)]
pub struct Form {
    holder: PageObjectHolder,
    form_stream: Rc<Stream>,
}

impl Deref for Form {
    type Target = PageObjectHolder;
    fn deref(&self) -> &PageObjectHolder {
        &self.holder
    }
}

impl DerefMut for Form {
    fn deref_mut(&mut self) -> &mut PageObjectHolder {
        &mut self.holder
    }
}

impl Form {
    /// `CPDF_Form::ChooseResourcesDict`: helper method to choose the first
    /// resources dictionary there is.
    pub fn choose_resources_dict(
        resources: Option<Rc<Dictionary>>,
        parent_resources: Option<Rc<Dictionary>>,
        page_resources: Option<Rc<Dictionary>>,
    ) -> Option<Rc<Dictionary>> {
        resources.or(parent_resources).or(page_resources)
    }

    /// `CPDF_Form(CPDF_Document* document, RetainPtr<CPDF_Dictionary>
    /// pPageResources, RetainPtr<CPDF_Stream> pFormStream)`
    pub fn new(
        doc: &Rc<Document>,
        page_resources: Option<Rc<Dictionary>>,
        form_stream: Rc<Stream>,
    ) -> Self {
        Self::with_parent_resources(doc, page_resources, form_stream, None)
    }

    /// `CPDF_Form(CPDF_Document* document, RetainPtr<CPDF_Dictionary>
    /// pPageResources, RetainPtr<CPDF_Stream> pFormStream, CPDF_Dictionary*
    /// pParentResources)`
    pub fn with_parent_resources(
        doc: &Rc<Document>,
        page_resources: Option<Rc<Dictionary>>,
        form_stream: Rc<Stream>,
        parent_resources: Option<Rc<Dictionary>>,
    ) -> Self {
        let dict = form_stream.get_dict();
        let resources = Self::choose_resources_dict(
            dict.get_dict_for("Resources"),
            parent_resources,
            page_resources.clone(),
        );
        let mut holder = PageObjectHolder::new(doc, dict, page_resources, resources);
        holder.load_transparency_info();
        Form {
            holder,
            form_stream,
        }
    }

    /// `CPDF_Form::ParseContent()`: parses the content with an initial
    /// graphics state.
    pub fn parse_content(&mut self) {
        self.parse_content_internal(None, None, None, None);
    }

    /// `CPDF_Form::ParseContent(const CPDF_AllStates* pGraphicStates, const
    /// CFX_Matrix* pParentMatrix, RecursionState* recursion_state)`
    pub fn parse_content_with(
        &mut self,
        graphic_states: Option<&AllStates>,
        parent_matrix: Option<&Matrix>,
        recursion_state: Option<&mut RecursionState>,
    ) {
        self.parse_content_internal(graphic_states, parent_matrix, None, recursion_state);
    }

    /// `CPDF_Form::ParseContentInternal`
    fn parse_content_internal(
        &mut self,
        graphic_states: Option<&AllStates>,
        parent_matrix: Option<&Matrix>,
        type3_char: Option<&Type3Char>,
        recursion_state: Option<&mut RecursionState>,
    ) {
        if self.get_parse_state() != ParseState::NotParsed {
            return;
        }

        let mut own_recursion_state = RecursionState::default();
        contentparser::parse_form(
            &self.form_stream,
            &mut self.holder,
            graphic_states,
            parent_matrix,
            type3_char,
            recursion_state.unwrap_or(&mut own_recursion_state),
        );
    }

    /// `CPDF_Form::HasPageObjects`
    pub fn has_page_objects(&self) -> bool {
        self.page_objects().iter().any(|object| object.is_active())
    }

    /// `CPDF_Form::CalcBoundingBox`: the box of the objects. The form's
    /// /BBox is not looked at.
    pub fn calc_bounding_box(&self) -> FloatRect {
        if !self.has_page_objects() {
            return FloatRect::default();
        }

        let mut left = 1000000.0_f32;
        let mut right = -1000000.0_f32;
        let mut bottom = 1000000.0_f32;
        let mut top = -1000000.0_f32;
        for object in self.page_objects() {
            if !object.is_active() {
                continue;
            }
            let rect = object.get_rect();
            left = std_min(left, rect.left);
            right = std_max(right, rect.right);
            bottom = std_min(bottom, rect.bottom);
            top = std_max(top, rect.top);
        }
        FloatRect::new(left, bottom, right, top)
    }

    /// `CPDF_Form::GetStream`
    pub fn get_stream(&self) -> &Rc<Stream> {
        &self.form_stream
    }

    /// `CPDF_Form::GetBitmapAndMatrixFromSoleImageOfForm`. As in PDFium it
    /// is the first object that has to be the image, active or not. `None`
    /// also if the image cannot be decoded, where PDFium returns a null
    /// bitmap with the matrix.
    pub fn get_bitmap_and_matrix_from_sole_image_of_form(&self) -> Option<(Rc<DIBitmap>, Matrix)> {
        if self.get_active_page_object_count() != 1 {
            return None;
        }

        let image_object = self.page_objects().first()?.as_image()?;
        let bitmap = image_object.get_independent_bitmap()?;
        Some((Rc::new(bitmap), *image_object.matrix()))
    }
}

/// `CPDF_Font::FormIface`: a form is the content of a glyph of a Type 3 font.
impl FormIface for Form {
    /// `CPDF_Form::ParseContentForType3Char`
    fn parse_content_for_type3_char(&mut self, type3_char: &Rc<Type3Char>) {
        self.parse_content_internal(None, None, Some(type3_char), None);
    }

    fn has_page_objects(&self) -> bool {
        Form::has_page_objects(self)
    }

    fn calc_bounding_box(&self) -> FloatRect {
        Form::calc_bounding_box(self)
    }

    fn get_bitmap_and_matrix_from_sole_image_of_form(&self) -> Option<(Rc<DIBitmap>, Matrix)> {
        Form::get_bitmap_and_matrix_from_sole_image_of_form(self)
    }
}

/// `CPDF_Font::FormFactoryIface`, which in PDFium is `CPDF_DocPageData`. A
/// Type 3 font holds on to its factory, and the page data holds the fonts,
/// so here it is a type of its own.
#[derive(Debug, Clone, Copy, Default)]
pub struct FormFactory;

impl FormFactoryIface for FormFactory {
    /// `CPDF_DocPageData::CreateForm`
    fn create_form(
        &self,
        document: &Rc<Document>,
        page_resources: Option<Rc<Dictionary>>,
        form_stream: Rc<Stream>,
    ) -> Box<dyn FormIface> {
        Box::new(Form::new(document, page_resources, form_stream))
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;
    use crate::docpagedata::DocPageData;
    use crate::pathobject::PathObject;
    use crate::test_support::{dict, int, name, nums, stream, stream_ref, test_document};

    #[test]
    fn form_matrix_and_box() {
        let doc = test_document();
        let content = b"0 0 10 10 re f 90 90 20 20 re f";
        let entries = vec![
            ("Matrix", nums(&[2.0, 0.0, 0.0, 2.0, 5.0, 5.0])),
            ("BBox", nums(&[0.0, 0.0, 100.0, 100.0])),
        ];
        let mut form = Form::new(&doc, None, stream(content, entries));
        assert!(!form.has_page_objects());
        assert_eq!(form.calc_bounding_box(), FloatRect::default());
        form.parse_content();
        assert_eq!(form.get_parse_state(), ParseState::Parsed);
        // The matrix of the form is in the objects.
        assert_eq!(
            form.calc_bounding_box(),
            FloatRect::new(5.0, 5.0, 225.0, 225.0)
        );
        // The clip is left out for what is inside of it.
        let clips: Vec<_> = form
            .page_objects()
            .iter()
            .map(|object| object.clip_path().has_ref())
            .collect();
        assert_eq!(clips, [false, true]);
        // Parsing again does nothing.
        form.parse_content();
        assert_eq!(form.get_page_object_count(), 2);
        assert!(
            form.get_bitmap_and_matrix_from_sole_image_of_form()
                .is_none()
        );
    }

    #[test]
    fn tile() {
        let doc = test_document();
        let page_data = DocPageData::from_document(&doc).unwrap();
        let entries = vec![
            ("PatternType", int(1)),
            ("PaintType", int(2)),
            ("BBox", nums(&[0.0, 0.0, 8.0, 8.0])),
            ("XStep", int(-8)),
            ("YStep", int(9)),
        ];
        let pattern = page_data
            .get_pattern(
                stream(b"1 0 0 rg 0 0 4 4 re f", entries).into(),
                &Matrix::new(3.0, 0.0, 0.0, 3.0, 0.0, 0.0),
            )
            .unwrap();
        let tiling = pattern.as_tiling_pattern().unwrap();
        let mut object = PathObject::new(0);
        object.mutable_general_state().set_fill_alpha(0.5);
        let form = tiling.load(&object).unwrap();
        assert!(!tiling.colored());
        assert_eq!((tiling.x_step(), tiling.y_step()), (8.0, 9.0));
        assert_eq!(tiling.bbox(), FloatRect::new(0.0, 0.0, 8.0, 8.0));
        let object = &form.page_objects()[0];
        assert_eq!(*object.get_rect(), FloatRect::new(0.0, 0.0, 12.0, 12.0));
        assert_eq!(object.general_state().get_fill_alpha(), 0.5);

        // A dictionary has no content.
        let entries = vec![("PatternType", int(1))];
        let pattern = page_data.get_pattern(dict(entries).into(), &Matrix::IDENTITY);
        let pattern = pattern.unwrap();
        assert!(pattern.as_tiling_pattern().unwrap().load(object).is_none());
    }

    #[test]
    fn type3_glyphs() {
        let doc = test_document();
        let page_data = DocPageData::from_document(&doc).unwrap();
        let glyph = |content: &[u8]| stream_ref(&doc, content, vec![]);
        let glyphs = dict(vec![
            ("a", glyph(b"500 0 0 0 400 300 d1 0 0 400 300 re f")),
            ("b", glyph(b"600 0 d0 1 0 0 rg 0 0 100 100 re f")),
        ]);
        let differences = parser::Array::new();
        differences.append(parser::Number::new_int(97));
        differences.append(parser::Name::new("a"));
        differences.append(parser::Name::new("b"));
        let font_dict = dict(vec![
            ("Type", name("Font")),
            ("Subtype", name("Type3")),
            ("FontMatrix", nums(&[0.001, 0.0, 0.0, 0.001, 0.0, 0.0])),
            ("FirstChar", int(97)),
            ("Widths", nums(&[500.0, 600.0])),
            (
                "Encoding",
                dict(vec![("Differences", differences.into())]).into(),
            ),
            ("CharProcs", glyphs.into()),
        ]);
        let font = page_data.get_font(&font_dict).unwrap();
        let type3 = font.as_type3_font().unwrap();
        let first = type3.load_char(97).unwrap();
        assert!(!first.colored());
        assert_eq!(first.width(), 500);
        let form = first.form().unwrap();
        assert!(form.has_page_objects());
        assert_eq!(
            form.calc_bounding_box(),
            FloatRect::new(0.0, 0.0, 400.0, 300.0)
        );
        assert!(type3.load_char(98).unwrap().colored());
        assert!(type3.load_char(99).is_none());

        // A font goes with its document, though its glyphs may hold it.
        let weak = Rc::downgrade(&font);
        drop((font, first, form, page_data, doc));
        assert!(weak.upgrade().is_none());
    }
}
