// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_pageobject.cpp, cpdf_pageobject.h

//! `CPDF_PageObject`: what a content stream draws, one thing at a time.
//!
//! PDFium has a base class with five subclasses. Here the members of the
//! base class are [`PageObjectBase`], which each of the five has inside and
//! dereferences to, and [`PageObject`] is one of the five.

use std::ops::{Deref, DerefMut};

use fxcrt::{ByteString, FloatRect, Matrix, Rect};

use crate::contentmarks::ContentMarks;
use crate::formobject::FormObject;
use crate::graphicstates::GraphicStates;
use crate::imageobject::ImageObject;
use crate::pathobject::PathObject;
use crate::shadingobject::ShadingObject;
use crate::textobject::TextObject;

/// `CPDF_PageObject::Type`. The values are those of the public API
/// (`FPDF_PAGEOBJ_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageObjectType {
    Text = 1,
    Path = 2,
    Image = 3,
    Shading = 4,
    Form = 5,
}

/// `CPDF_PageObject::kNoContentStream`
pub const NO_CONTENT_STREAM: i32 = -1;

/// The members of `CPDF_PageObject`. It dereferences to its
/// [`GraphicStates`], where PDFium has a getter for each of their parts.
#[derive(Debug, Clone)]
pub struct PageObjectBase {
    graphic_states: GraphicStates,
    rect: FloatRect,
    original_rect: FloatRect,
    original_matrix: Matrix,
    content_marks: ContentMarks,
    dirty: bool,
    matrix_dirty: bool,
    is_active: bool,
    content_stream: i32,
    resource_name: ByteString,
}

impl Deref for PageObjectBase {
    type Target = GraphicStates;
    fn deref(&self) -> &GraphicStates {
        &self.graphic_states
    }
}

impl DerefMut for PageObjectBase {
    fn deref_mut(&mut self) -> &mut GraphicStates {
        &mut self.graphic_states
    }
}

impl PageObjectBase {
    /// `CPDF_PageObject(int32_t content_stream)`
    pub(crate) fn new(content_stream: i32) -> Self {
        PageObjectBase {
            graphic_states: GraphicStates::new(),
            rect: FloatRect::default(),
            original_rect: FloatRect::default(),
            original_matrix: Matrix::IDENTITY,
            content_marks: ContentMarks::new(),
            dirty: false,
            matrix_dirty: false,
            is_active: true,
            content_stream,
            resource_name: ByteString::new(),
        }
    }

    /// `CPDF_PageObject::CopyData` into a new object that has no content
    /// stream.
    pub(crate) fn copy_data(&self) -> Self {
        PageObjectBase {
            graphic_states: self.graphic_states.clone(),
            rect: self.rect,
            dirty: true,
            ..Self::new(NO_CONTENT_STREAM)
        }
    }

    /// `CPDF_PageObject::graphic_states`
    pub fn graphic_states(&self) -> &GraphicStates {
        &self.graphic_states
    }

    /// `CPDF_PageObject::SetDirty`
    pub fn set_dirty(&mut self, value: bool) {
        self.dirty = value;
    }

    /// `CPDF_PageObject::IsDirty`
    pub fn is_dirty(&self) -> bool {
        self.dirty || self.matrix_dirty
    }

    /// `CPDF_PageObject::SetMatrixDirty`
    pub fn set_matrix_dirty(&mut self, value: bool) {
        self.matrix_dirty = value;
    }

    /// `CPDF_PageObject::SetIsActive`: an object that is not active is
    /// neither drawn nor counted.
    pub fn set_is_active(&mut self, value: bool) {
        if self.is_active != value {
            self.is_active = value;
            self.dirty = true;
        }
    }

    /// `CPDF_PageObject::IsActive`
    pub fn is_active(&self) -> bool {
        self.is_active
    }

    /// `CPDF_PageObject::TransformClipPath`
    pub fn transform_clip_path(&mut self, matrix: &Matrix) {
        let clip_path = self.mutable_clip_path();
        if !clip_path.has_ref() {
            return;
        }
        clip_path.transform(matrix);
        self.set_dirty(true);
    }

    /// `CPDF_PageObject::SetOriginalRect`
    pub fn set_original_rect(&mut self, rect: &FloatRect) {
        self.original_rect = *rect;
    }

    /// `CPDF_PageObject::GetOriginalRect`: the box of a text or an image
    /// before its matrix is applied.
    pub fn get_original_rect(&self) -> &FloatRect {
        &self.original_rect
    }

    /// `CPDF_PageObject::SetRect`
    pub fn set_rect(&mut self, rect: &FloatRect) {
        self.rect = *rect;
    }

    /// `CPDF_PageObject::GetRect`: the box of the object, in the space of
    /// the page or the form that it is in.
    pub fn get_rect(&self) -> &FloatRect {
        &self.rect
    }

    /// `CPDF_PageObject::GetBBox`
    pub fn get_bbox(&self) -> Rect {
        self.rect.get_outer_rect()
    }

    /// `CPDF_PageObject::GetTransformedBBox`
    pub fn get_transformed_bbox(&self, matrix: &Matrix) -> Rect {
        matrix.transform_rect(&self.rect).get_outer_rect()
    }

    /// `CPDF_PageObject::GetContentMarks`
    pub fn get_content_marks(&self) -> &ContentMarks {
        &self.content_marks
    }

    /// `CPDF_PageObject::SetContentMarks`
    pub fn set_content_marks(&mut self, marks: &ContentMarks) {
        self.content_marks = marks.clone();
    }

    /// `CPDF_PageObject::GetContentStream`: what content stream the object
    /// was parsed from in its page. This number is the index of the content
    /// stream in the /Contents array, or 0 if there is a single content
    /// stream; [`NO_CONTENT_STREAM`] for an object that was not parsed.
    ///
    /// If the object is spread among more than one content stream, this is
    /// the index of the last stream.
    pub fn get_content_stream(&self) -> i32 {
        self.content_stream
    }

    /// `CPDF_PageObject::SetContentStream`
    pub fn set_content_stream(&mut self, content_stream: i32) {
        self.content_stream = content_stream;
    }

    /// `CPDF_PageObject::GetResourceName`: the name of the font, the image
    /// or the form in the resources.
    pub fn get_resource_name(&self) -> &ByteString {
        &self.resource_name
    }

    /// `CPDF_PageObject::SetResourceName`
    pub fn set_resource_name(&mut self, resource_name: &ByteString) {
        self.resource_name = resource_name.clone();
    }

    /// `CPDF_PageObject::GetGraphicsResourceNames`
    pub fn get_graphics_resource_names(&self) -> &[ByteString] {
        self.general_state().get_graphics_resource_names()
    }

    /// `CPDF_PageObject::original_matrix`: only used by images.
    pub fn original_matrix(&self) -> &Matrix {
        &self.original_matrix
    }

    /// `CPDF_PageObject::InitializeOriginalMatrix`
    pub(crate) fn initialize_original_matrix(&mut self, matrix: &Matrix) {
        self.original_matrix = *matrix;
    }
}

/// Makes a page object dereference to its [`PageObjectBase`].
macro_rules! impl_page_object {
    ($name:ident) => {
        impl std::ops::Deref for $name {
            type Target = $crate::pageobject::PageObjectBase;
            fn deref(&self) -> &Self::Target {
                &self.base
            }
        }

        impl std::ops::DerefMut for $name {
            fn deref_mut(&mut self) -> &mut Self::Target {
                &mut self.base
            }
        }
    };
}
pub(crate) use impl_page_object;

/// `CPDF_PageObject`: represents an object within the page, like a form or
/// image. Not to be confused with the PDF spec's page object that lives in a
/// page tree, which is represented by [`Page`](crate::page::Page).
#[derive(Debug)]
pub enum PageObject {
    Text(TextObject),
    Path(PathObject),
    Image(ImageObject),
    Shading(ShadingObject),
    Form(FormObject),
}

impl Deref for PageObject {
    type Target = PageObjectBase;
    fn deref(&self) -> &PageObjectBase {
        match self {
            PageObject::Text(object) => object,
            PageObject::Path(object) => object,
            PageObject::Image(object) => object,
            PageObject::Shading(object) => object,
            PageObject::Form(object) => object,
        }
    }
}

impl DerefMut for PageObject {
    fn deref_mut(&mut self) -> &mut PageObjectBase {
        match self {
            PageObject::Text(object) => object,
            PageObject::Path(object) => object,
            PageObject::Image(object) => object,
            PageObject::Shading(object) => object,
            PageObject::Form(object) => object,
        }
    }
}

impl PageObject {
    /// `CPDF_PageObject::GetType`
    pub fn get_type(&self) -> PageObjectType {
        match self {
            PageObject::Text(_) => PageObjectType::Text,
            PageObject::Path(_) => PageObjectType::Path,
            PageObject::Image(_) => PageObjectType::Image,
            PageObject::Shading(_) => PageObjectType::Shading,
            PageObject::Form(_) => PageObjectType::Form,
        }
    }

    /// `CPDF_PageObject::Transform`: applies a matrix after that of the
    /// object. The clip stays, but for a shading.
    pub fn transform(&mut self, matrix: &Matrix) {
        match self {
            PageObject::Text(object) => object.transform(matrix),
            PageObject::Path(object) => object.transform(matrix),
            PageObject::Image(object) => object.transform(matrix),
            PageObject::Shading(object) => object.transform(matrix),
            PageObject::Form(object) => object.transform(matrix),
        }
    }

    /// `CPDF_PageObject::AsText`
    pub fn as_text(&self) -> Option<&TextObject> {
        match self {
            PageObject::Text(object) => Some(object),
            _ => None,
        }
    }

    /// `CPDF_PageObject::AsPath`
    pub fn as_path(&self) -> Option<&PathObject> {
        match self {
            PageObject::Path(object) => Some(object),
            _ => None,
        }
    }

    /// `CPDF_PageObject::AsImage`
    pub fn as_image(&self) -> Option<&ImageObject> {
        match self {
            PageObject::Image(object) => Some(object),
            _ => None,
        }
    }

    /// `CPDF_PageObject::AsShading`
    pub fn as_shading(&self) -> Option<&ShadingObject> {
        match self {
            PageObject::Shading(object) => Some(object),
            _ => None,
        }
    }

    /// `CPDF_PageObject::AsForm`
    pub fn as_form(&self) -> Option<&FormObject> {
        match self {
            PageObject::Form(object) => Some(object),
            _ => None,
        }
    }

    /// `CPDF_PageObject::IsText`
    pub fn is_text(&self) -> bool {
        self.as_text().is_some()
    }

    /// `CPDF_PageObject::IsPath`
    pub fn is_path(&self) -> bool {
        self.as_path().is_some()
    }

    /// `CPDF_PageObject::IsImage`
    pub fn is_image(&self) -> bool {
        self.as_image().is_some()
    }

    /// `CPDF_PageObject::IsShading`
    pub fn is_shading(&self) -> bool {
        self.as_shading().is_some()
    }

    /// `CPDF_PageObject::IsForm`
    pub fn is_form(&self) -> bool {
        self.as_form().is_some()
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;

    #[test]
    fn dirty_and_active() {
        let mut object = PageObject::Path(PathObject::new(3));
        assert_eq!(object.get_type(), PageObjectType::Path);
        assert!(object.is_path() && !object.is_text() && !object.is_form());
        assert_eq!(object.get_content_stream(), 3);
        assert!(object.is_active() && !object.is_dirty());
        object.set_is_active(true);
        assert!(!object.is_dirty());
        object.set_is_active(false);
        assert!(!object.is_active() && object.is_dirty());
        object.set_dirty(false);
        object.set_matrix_dirty(true);
        assert!(object.is_dirty());
        object.set_matrix_dirty(false);
        // Nothing to transform.
        object.transform_clip_path(&Matrix::IDENTITY);
        assert!(!object.is_dirty() && !object.clip_path().has_ref());
    }
}
