// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: fpdfsdk/cpdfsdk_renderpage.cpp, fpdf_view.cpp, fpdf_progressive.cpp;
// core/fpdfapi/render/cpdf_pagerendercontext.cpp

//! What `FPDF_RenderPageBitmap` and the functions next to it do.
//!
//! `CPDF_PageRenderContext`, which PDFium keeps in the page for as long as a
//! drawing may go on, is what is local in [`render_page`].

use std::rc::Rc;

use fpdfdoc::annot_list::AnnotList;
use fpdfdoc::oc_context::{OcContext, UsageType};
use fxcrt::{FloatRect, Matrix, Rect};
use fxge::device::RenderDevice;
use fxge::dib::BitmapRef;
use page::page::Page;

use crate::annot::display_annots;
use crate::progressiverenderer::{ProgressiveRenderer, RenderProgress};
use crate::rendercontext::{RenderContext, RenderControl};
use crate::renderoptions::{ColorMode, ColorScheme, RenderOptions};

/// The flags of `FPDF_RenderPageBitmap`, with the values that they have in
/// public/fpdfview.h.
pub mod render_flags {
    /// `FPDF_ANNOT`: draw the annotations, but not the fields of forms.
    pub const ANNOT: u32 = 0x01;
    /// `FPDF_LCD_TEXT`: draw text for the stripes of an LCD.
    pub const LCD_TEXT: u32 = 0x02;
    /// `FPDF_NO_NATIVETEXT`: does nothing here.
    pub const NO_NATIVETEXT: u32 = 0x04;
    /// `FPDF_GRAYSCALE`
    pub const GRAYSCALE: u32 = 0x08;
    /// `FPDF_REVERSE_BYTE_ORDER`: write RGBA in place of BGRA.
    pub const REVERSE_BYTE_ORDER: u32 = 0x10;
    /// `FPDF_CONVERT_FILL_TO_STROKE`: with a colour scheme, draw the
    /// outlines of filled paths.
    pub const CONVERT_FILL_TO_STROKE: u32 = 0x20;
    /// `FPDF_RENDER_LIMITEDIMAGECACHE`
    pub const RENDER_LIMITEDIMAGECACHE: u32 = 0x200;
    /// `FPDF_RENDER_FORCEHALFTONE`
    pub const RENDER_FORCEHALFTONE: u32 = 0x400;
    /// `FPDF_PRINTING`: optional content and annotations as for printing.
    pub const PRINTING: u32 = 0x800;
    /// `FPDF_RENDER_NO_SMOOTHTEXT`
    pub const RENDER_NO_SMOOTHTEXT: u32 = 0x1000;
    /// `FPDF_RENDER_NO_SMOOTHIMAGE`
    pub const RENDER_NO_SMOOTHIMAGE: u32 = 0x2000;
    /// `FPDF_RENDER_NO_SMOOTHPATH`
    pub const RENDER_NO_SMOOTHPATH: u32 = 0x4000;
}

/// How to draw a page.
#[derive(Clone, Copy, Default)]
pub struct PageRenderOptions<'a> {
    /// [`render_flags`]
    pub flags: u32,
    /// Colours for all paths and all text, of
    /// `FPDF_RenderPageBitmapWithColorScheme_Start`.
    pub color_scheme: Option<ColorScheme>,
    /// Asked between the page objects; true stops the drawing. See
    /// [`RenderControl`].
    pub cancel: Option<&'a dyn Fn() -> bool>,
}

impl PageRenderOptions<'_> {
    /// Options that only have flags.
    pub fn with_flags(flags: u32) -> Self {
        PageRenderOptions {
            flags,
            ..Self::default()
        }
    }

    fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    /// The first part of `RenderPageImpl`.
    fn to_render_options(self, page: &Page) -> RenderOptions {
        let mut render_options = RenderOptions::new();
        let options = render_options.get_options_mut();
        options.clear_type = self.has(render_flags::LCD_TEXT);
        options.no_native_text = self.has(render_flags::NO_NATIVETEXT);
        options.limited_image_cache = self.has(render_flags::RENDER_LIMITEDIMAGECACHE);
        options.force_halftone = self.has(render_flags::RENDER_FORCEHALFTONE);
        options.no_text_smooth = self.has(render_flags::RENDER_NO_SMOOTHTEXT);
        options.no_image_smooth = self.has(render_flags::RENDER_NO_SMOOTHIMAGE);
        options.no_path_smooth = self.has(render_flags::RENDER_NO_SMOOTHPATH);
        if self.color_scheme.is_some() {
            options.convert_fill_to_stroke = self.has(render_flags::CONVERT_FILL_TO_STROKE);
        }

        // Grayscale output
        if self.has(render_flags::GRAYSCALE) {
            render_options.set_color_mode(ColorMode::Gray);
        }

        if let Some(color_scheme) = self.color_scheme {
            render_options.set_color_mode(ColorMode::ForcedColor);
            render_options.set_color_scheme(color_scheme);
        }

        let usage = if self.has(render_flags::PRINTING) {
            UsageType::Print
        } else {
            UsageType::View
        };
        render_options.set_oc_context(Some(OcContext::new(page.get_document(), usage)));
        render_options
    }
}

/// `CPDFSDK_RenderPage` (`RenderPageImpl`): draws a page on a device, with
/// `matrix` from the page to the device, inside of `clipping_rect`. The
/// content of the page has to be parsed.
pub fn render_page(
    page: &Page,
    device: &mut RenderDevice,
    matrix: &Matrix,
    clipping_rect: &Rect,
    options: &PageRenderOptions<'_>,
) -> RenderProgress {
    let render_options = options.to_render_options(page);

    device.save_state();
    device.set_base_clip(clipping_rect);
    device.set_clip_rect(clipping_rect);
    let control = RenderControl::for_area(options.cancel, clipping_rect);
    let mut context = RenderContext::for_page(page, &control);
    context.append_layer(page, matrix);

    if options.has(render_flags::ANNOT) {
        let annots = AnnotList::new(page.get_document(), page.get_dict(), page.get_page_width());
        let is_printing = options.has(render_flags::PRINTING);
        display_annots(
            &annots,
            page,
            &mut context,
            is_printing,
            matrix,
            /*show_widget=*/ false,
        );
    }

    let progress = ProgressiveRenderer::new(&context, device, &render_options).start();
    device.restore_state(false);
    progress
}

/// `FPDF_RenderPageBitmap`, and `FPDF_RenderPageBitmapWithColorScheme_Start`
/// without pauses: draws a page so that it fills the part of `bitmap` from
/// (`start_x`, `start_y`) with the size `size_x` by `size_y`, turned by
/// `rotate` quarters clockwise.
///
/// What is behind the page stays, so that the bitmap is filled with white
/// before, as a rule. The content of the page has to be parsed.
#[allow(clippy::too_many_arguments)]
pub fn render_page_bitmap(
    page: &Page,
    bitmap: &BitmapRef,
    start_x: i32,
    start_y: i32,
    size_x: i32,
    size_y: i32,
    rotate: i32,
    options: &PageRenderOptions<'_>,
) -> RenderProgress {
    // `CPDFSDK_RenderPageWithContext`
    let rect = Rect::new(
        start_x,
        start_y,
        start_x.wrapping_add(size_x),
        start_y.wrapping_add(size_y),
    );
    let matrix = page.get_display_matrix_for_rect(&rect, rotate);
    render_to_bitmap(page, bitmap, &matrix, &rect, options)
}

/// `FPDF_RenderPageBitmapWithMatrix`: draws a page with a matrix that is
/// applied after that which puts the page at the origin at 72 pixels per
/// inch. `clipping` is in pixels; without one nothing is seen.
pub fn render_page_bitmap_with_matrix(
    page: &Page,
    bitmap: &BitmapRef,
    matrix: Option<&Matrix>,
    clipping: Option<&FloatRect>,
    options: &PageRenderOptions<'_>,
) -> RenderProgress {
    let clip_rect = clipping.copied().unwrap_or_default().to_fx_rect();
    let mut transform_matrix = page.get_display_matrix();
    if let Some(matrix) = matrix {
        transform_matrix *= *matrix;
    }
    render_to_bitmap(page, bitmap, &transform_matrix, &clip_rect, options)
}

fn render_to_bitmap(
    page: &Page,
    bitmap: &BitmapRef,
    matrix: &Matrix,
    clip_rect: &Rect,
    options: &PageRenderOptions<'_>,
) -> RenderProgress {
    let Some(mut device) = RenderDevice::create_for_bitmap(
        Rc::clone(bitmap),
        None,
        options.has(render_flags::REVERSE_BYTE_ORDER),
    ) else {
        return RenderProgress::Failed;
    };
    render_page(page, &mut device, matrix, clip_rect, options)
}
