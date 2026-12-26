// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_annot.cpp, cpdf_annotlist.cpp

//! The drawing of annotations: the parts of `CPDF_Annot` and
//! `CPDF_AnnotList` that need the renderer. The rest is
//! [`fpdfdoc::annot`] and [`fpdfdoc::annot_list`].
//!
//! The form of an appearance is made for each drawing; PDFium keeps it in
//! the annotation.

use std::rc::Rc;

use fpdfdoc::annot::{Annot, AnnotSubtype, AppearanceMode, annotation_flags, get_annot_ap};
use fpdfdoc::annot_list::AnnotList;
use fxcrt::Matrix;
use fxge::device::RenderDevice;
use page::form::Form;
use page::page::Page;

use crate::rendercontext::{RenderContext, RenderControl};

/// `CPDF_Annot::GetAPForm`: the appearance of an annotation, parsed.
fn get_ap_form(page: &Page, annot: &Annot, mode: AppearanceMode) -> Option<Rc<Form>> {
    let stream = get_annot_ap(annot.get_annot_dict(), mode)?;
    let mut form = Form::new(page.get_document(), page.get_resources().cloned(), stream);
    form.parse_content();
    Some(Rc::new(form))
}

/// `AnnotGetMatrix`: the appearance, and the matrix that puts it into the
/// rectangle of the annotation.
fn annot_get_matrix(
    page: &Page,
    annot: &Annot,
    mode: AppearanceMode,
    user2device: &Matrix,
) -> Option<(Rc<Form>, Matrix)> {
    let form = get_ap_form(page, annot, mode)?;

    let form_matrix = form.get_dict().get_matrix_for("Matrix");
    let form_bbox = form_matrix.transform_rect(&form.get_dict().get_rect_for("BBox"));
    let mut matrix = Matrix::IDENTITY;
    let rect = annot.get_rect();
    matrix.match_rect(&rect, &form_bbox);

    // Compensate for page rotation.
    if annot.get_flags() & annotation_flags::NO_ROTATE != 0 && page.get_page_rotation() != 0 {
        // Rotate annotation rect around top-left angle (according to the
        // specification).
        let offset_x = rect.left;
        let offset_y = rect.top;
        matrix.concat(&Matrix::new(1.0, 0.0, 0.0, 1.0, -offset_x, -offset_y));
        // The rotation is in fractions of pi/2.
        let angle = std::f32::consts::PI / 2.0 * page.get_page_rotation() as f32;
        matrix.rotate(angle);
        matrix.concat(&Matrix::new(1.0, 0.0, 0.0, 1.0, offset_x, offset_y));
    }

    matrix.concat(user2device);
    Some((form, matrix))
}

/// `CPDF_Annot::DrawAppearance`: draws an annotation on a device. False if
/// it has nothing to draw.
pub fn draw_appearance(
    annot: &Annot,
    page: &Page,
    device: &mut RenderDevice,
    user2device: &Matrix,
    mode: AppearanceMode,
) -> bool {
    let control = RenderControl::default();
    let mut context = RenderContext::for_page(page, &control);
    if !draw_in_context(annot, page, &mut context, user2device, mode) {
        return false;
    }
    context.render(device, None, None);
    true
}

/// `CPDF_Annot::DrawInContext`: adds an annotation to what `context` draws.
/// False if it has nothing to draw.
pub fn draw_in_context(
    annot: &Annot,
    page: &Page,
    context: &mut RenderContext<'_>,
    user2device: &Matrix,
    mode: AppearanceMode,
) -> bool {
    if !annot.should_draw_annotation() {
        return false;
    }

    // If for a reason the object is no longer hidden, but still does not
    // have its "AP" generated, generate it now.
    annot.generate_ap_if_needed(page.get_document());

    let Some((form, matrix)) = annot_get_matrix(page, annot, mode, user2device) else {
        return false;
    };

    context.append_form_layer(form, &matrix);
    true
}

/// `CPDF_AnnotList::DisplayPass`
fn display_pass(
    annots: &AnnotList,
    page: &Page,
    context: &mut RenderContext<'_>,
    printing: bool,
    matrix: &Matrix,
    widget_pass: bool,
) {
    for annot in annots.iter() {
        let is_widget = annot.get_subtype() == AnnotSubtype::Widget;
        if widget_pass != is_widget {
            continue;
        }

        let annot_flags = annot.get_flags();
        if annot_flags & annotation_flags::HIDDEN != 0 {
            continue;
        }

        if printing && annot_flags & annotation_flags::PRINT == 0 {
            continue;
        }

        if !printing && annot_flags & annotation_flags::NO_VIEW != 0 {
            continue;
        }

        draw_in_context(annot, page, context, matrix, AppearanceMode::Normal);
    }
}

/// `CPDF_AnnotList::DisplayAnnots`: adds the annotations of a page to what
/// `context` draws; the fields of forms after the others, if they are to be
/// there.
pub fn display_annots(
    annots: &AnnotList,
    page: &Page,
    context: &mut RenderContext<'_>,
    printing: bool,
    user2device: &Matrix,
    show_widget: bool,
) {
    display_pass(annots, page, context, printing, user2device, false);
    if show_widget {
        display_pass(annots, page, context, printing, user2device, true);
    }
}
