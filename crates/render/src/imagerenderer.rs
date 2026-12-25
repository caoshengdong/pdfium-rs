// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/render/cpdf_imagerenderer.cpp, cpdf_imagerenderer.h;
// core/fpdfapi/page/cpdf_imageloader.cpp

//! `CPDF_ImageRenderer`: draws the images of a page, with the
//! `CPDF_ImageLoader` that gets them.
//!
//! `Start` and `Continue` are one here, and return `GetResult()`: false if
//! the device could not draw the image. The branches for Windows printers
//! are left out.

use std::rc::Rc;

use fxcrt::system::fxsys_roundf;
use fxcrt::{Matrix, Rect, Size};
use fxge::device::{DriverResult, RenderDevice};
use fxge::dib::{
    Argb, BlendMode, DIBitmap, DibFormat, DibSource, ResampleOptions, argb_encode, fxargb_b,
    fxargb_g, fxargb_r,
};
use fxge::fill_render_options::FillRenderOptions;
use fxge::path::Path;
use page::color::Color;
use page::colorspace::Family;
use page::dib::HUGE_IMAGE_SIZE;
use page::docpagedata::DocPageData;
use page::image::LoadedImage;
use page::imageobject::ImageObject;
use page::pageobject::PageObjectType;
use page::pattern::Pattern;

use crate::renderoptions::{ColorMode, RenderOptions};
use crate::renderstatus::{PaintedObject, RenderStatus};
use crate::util::new_bitmap;

/// `IsImageValueTooBig`
fn is_image_value_too_big(val: i32) -> bool {
    // Likely large enough for any real rendering need, but sufficiently small
    // that operations like val1 + val2 or -val will not overflow.
    const LIMIT: i32 = 256 * 1024 * 1024;
    val.checked_abs().is_none_or(|val| val >= LIMIT)
}

/// `CPDF_ImageRenderer`
pub struct ImageRenderer<'s, 'a> {
    render_status: &'s mut RenderStatus<'a>,
    obj_to_device: Matrix,
    image_matrix: Matrix,
    alpha: f32,
    blend_type: BlendMode,
    fill_argb: Argb,
    resample_options: ResampleOptions,
}

impl<'s, 'a> ImageRenderer<'s, 'a> {
    /// `CPDF_ImageRenderer(CPDF_RenderStatus* pStatus)`
    pub fn new(render_status: &'s mut RenderStatus<'a>) -> Self {
        ImageRenderer {
            render_status,
            obj_to_device: Matrix::IDENTITY,
            image_matrix: Matrix::IDENTITY,
            alpha: 0.0,
            blend_type: BlendMode::Normal,
            fill_argb: 0,
            resample_options: ResampleOptions::new(),
        }
    }

    /// `CPDF_ImageRenderer::Start(CPDF_ImageObject* pImageObject, const
    /// CFX_Matrix& mtObj2Device)`
    pub fn start_image_object(
        &mut self,
        image_object: &ImageObject,
        object2device: &Matrix,
    ) -> bool {
        self.blend_type = BlendMode::Normal;
        self.obj_to_device = *object2device;
        let Some(image) = image_object.get_image() else {
            return true;
        };
        if let Some(oc) = image.get_oc()
            && !self.get_render_options().check_ocg_dict_visible(&oc)
        {
            return true;
        }

        self.image_matrix = *image_object.matrix() * *object2device;
        // `StartLoadDIBBase` and `CPDF_ImageLoader`. PDFium goes on with
        // what the loader has if this rectangle is not valid, which is
        // nothing.
        if self.get_unit_rect().is_none() {
            return true;
        }
        let status = &self.render_status;
        let device = status.get_render_device();
        let max_size_required = Size {
            width: device.get_width(),
            height: device.get_height(),
        };
        let form_resource = status.get_form_resource().map(Rc::as_ref);
        let page_resource = status.get_page_resource().map(Rc::as_ref);
        let loaded = match status.get_context().get_page_cache() {
            Some(cache) => cache.get_cached_bitmap(
                image,
                form_resource,
                page_resource,
                status.get_group_family(),
                status.get_load_mask(),
                max_size_required,
            ),
            None => image.load_with_mask(
                form_resource,
                page_resource,
                status.get_group_family(),
                status.get_load_mask(),
                max_size_required,
            ),
        };
        match loaded {
            Ok(loaded) => self.start_render_dib_base(image_object, loaded),
            Err(_) => true,
        }
    }

    /// `CPDF_ImageRenderer::StartRenderDIBBase`
    fn start_render_dib_base(&mut self, image_object: &ImageObject, loaded: LoadedImage) -> bool {
        let Some(image) = image_object.get_image() else {
            return true;
        };
        let state = image_object.general_state();
        self.alpha = state.get_fill_alpha();
        let mut dibbase = Rc::clone(&loaded.bitmap);
        if self.get_render_options().color_mode_is(ColorMode::Alpha) && loaded.mask.is_none() {
            self.start_bitmap_alpha(&dibbase);
            return true;
        }
        if let Some(transfer_func) = self.render_status.transfer_func_of(image_object)
            && !transfer_func.get_identity()
        {
            let Some(translated) = transfer_func.translate_image(dibbase) else {
                return true;
            };
            dibbase = translated;
        }
        self.fill_argb = 0;
        let mut pattern = None;
        if dibbase.is_mask_format() {
            pattern = image_object
                .color_state()
                .get_fill_color()
                .filter(|color| color.is_pattern())
                .and_then(Color::get_pattern);
            self.fill_argb = self
                .render_status
                .get_fill_argb(image_object, PageObjectType::Image);
        } else if self.get_render_options().color_mode_is(ColorMode::Gray) {
            let Some(mut clone) = dibbase.realize() else {
                return true;
            };
            clone.convert_color_scale(/*is_white_on_black=*/ true);
            dibbase = Rc::new(clone);
        }
        self.resample_options = ResampleOptions::new();
        let options = *self.get_render_options().get_options();
        if options.force_halftone {
            self.resample_options.halftone = true;
        }

        if options.no_image_smooth {
            self.resample_options.no_smoothing = true;
        } else if image.is_interpol() {
            self.resample_options.interpolate_bilinear = true;
        }

        if let Some(mask) = &loaded.mask {
            self.draw_masked_image(dibbase, mask, loaded.matte_color);
            return true;
        }

        if let Some(pattern) = pattern {
            self.draw_pattern_image(image_object, &pattern, dibbase, loaded.matte_color);
            return true;
        }

        if self.alpha != 1.0
            || !state.has_ref()
            || !state.get_fill_op()
            || state.get_op_mode() != 0
            || state.get_blend_type() != BlendMode::Normal
            || state.get_stroke_alpha() != 1.0
            || state.get_fill_alpha() != 1.0
        {
            return self.start_dib_base(dibbase);
        }
        let page = self.render_status.get_context().get_page();
        let document = match page {
            Some(page) => Some(Rc::clone(page.get_document())),
            None => image.get_document(),
        };
        let page_resources = page.and_then(|page| page.get_page_resources());
        let cs_obj = image.get_dict().get_direct_object_for("ColorSpace");
        let color_space = document
            .and_then(|document| DocPageData::from_document(&document))
            .and_then(|data| data.get_color_space(cs_obj.as_ref(), page_resources.map(Rc::as_ref)));
        if let Some(color_space) = color_space
            && matches!(
                color_space.get_family(),
                Family::DeviceCMYK | Family::Separation | Family::DeviceN
            )
        {
            self.blend_type = BlendMode::Darken;
        }
        self.start_dib_base(dibbase)
    }

    /// `CPDF_ImageRenderer::Start(RetainPtr<CFX_DIBBase> pDIBBase, FX_ARGB
    /// bitmap_argb, const CFX_Matrix& mtImage2Device, const
    /// FXDIB_ResampleOptions& options)`
    pub fn start_dib(
        &mut self,
        dibbase: DibSource,
        bitmap_argb: Argb,
        image2device: &Matrix,
        options: &ResampleOptions,
    ) -> bool {
        self.fill_argb = bitmap_argb;
        self.alpha = 1.0;
        self.image_matrix = *image2device;
        self.resample_options = *options;
        self.blend_type = BlendMode::Normal;
        self.start_dib_base(dibbase)
    }

    /// `CPDF_ImageRenderer::GetDrawRect`
    fn get_draw_rect(&self) -> Rect {
        let mut rect = self.image_matrix.get_unit_rect().get_outer_rect();
        rect.intersect(self.render_status.get_render_device().get_clip_box());
        rect
    }

    /// `CPDF_ImageRenderer::GetDrawMatrix`
    fn get_draw_matrix(&self, rect: &Rect) -> Matrix {
        let mut new_matrix = self.image_matrix;
        new_matrix.translate(-rect.left as f32, -rect.top as f32);
        new_matrix
    }

    /// `CPDF_ImageRenderer::CalculateDrawImage`: draws an image as a mask,
    /// and takes the matte colour out of what is on the device.
    fn calculate_draw_image(
        &self,
        bitmap_device: &RenderDevice,
        dibbase: DibSource,
        new_matrix: &Matrix,
        rect: &Rect,
        matte_color: u32,
    ) -> Option<DIBitmap> {
        let mask_bitmap = new_bitmap(rect.width(), rect.height(), DibFormat::Rgb8bpp)?;
        {
            let mut mask_device =
                RenderDevice::create_for_bitmap(Rc::clone(&mask_bitmap), None, false)?;
            self.draw_on_new_device(&mut mask_device, dibbase, 0xffff_ffff, new_matrix);
        }
        let mut mask_bitmap = mask_bitmap.take();
        if matte_color != 0xffff_ffff
            && let Some(dest_bitmap) = bitmap_device.get_bitmap()
        {
            let matte = [
                fxargb_b(matte_color) as i32,
                fxargb_g(matte_color) as i32,
                fxargb_r(matte_color) as i32,
            ];
            let mut dest_bitmap = dest_bitmap.borrow_mut();
            for row in 0..rect.height() {
                let mask_scan = mask_bitmap.scanline(row);
                let dest_scan = dest_bitmap
                    .writable_scanline(row)
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut();
                for (mask, dest) in mask_scan.iter().zip(dest_scan) {
                    if *mask == 0 {
                        continue;
                    }
                    for (dest, matte) in dest.iter_mut().zip(matte) {
                        let orig = (i32::from(*dest) - matte) * 255 / i32::from(*mask) + matte;
                        *dest = orig.clamp(0, 255) as u8;
                    }
                }
            }
        }
        debug_assert!(!mask_bitmap.has_palette());
        mask_bitmap.convert_format(DibFormat::Mask8bpp);
        Some(mask_bitmap)
    }

    /// Draws an image with a new status and a new image renderer.
    fn draw_on_new_device(
        &self,
        device: &mut RenderDevice,
        dibbase: DibSource,
        bitmap_argb: Argb,
        matrix: &Matrix,
    ) {
        let mut status = RenderStatus::new(self.render_status.get_context(), device);
        status.set_drop_objects(self.render_status.get_drop_objects());
        status.initialize(None, None);
        ImageRenderer::new(&mut status).start_dib(
            dibbase,
            bitmap_argb,
            matrix,
            &self.resample_options,
        );
    }

    /// `CPDF_ImageRenderer::GetRenderOptions`
    fn get_render_options(&self) -> &RenderOptions {
        self.render_status.get_render_options()
    }

    /// `CPDF_ImageRenderer::DrawPatternImage`: an image mask that is painted
    /// with a pattern.
    fn draw_pattern_image(
        &mut self,
        image_object: &ImageObject,
        pattern: &Pattern,
        dibbase: DibSource,
        matte_color: u32,
    ) {
        let rect = self.get_draw_rect();
        if rect.is_empty() {
            return;
        }

        let Some(bitmap) = new_bitmap(rect.width(), rect.height(), DibFormat::Bgra) else {
            return;
        };
        let Some(mut bitmap_device) =
            RenderDevice::create_for_bitmap(Rc::clone(&bitmap), None, false)
        else {
            return;
        };

        let mut bitmap_status =
            RenderStatus::new(self.render_status.get_context(), &mut bitmap_device);
        bitmap_status.set_options(self.get_render_options().clone());
        bitmap_status.set_drop_objects(self.render_status.get_drop_objects());
        bitmap_status.initialize(None, None);

        let mut pattern_matrix = self.obj_to_device;
        pattern_matrix.translate(-rect.left as f32, -rect.top as f32);
        let object = PaintedObject::Image(image_object);
        match pattern {
            Pattern::Tiling(pattern) => {
                bitmap_status.draw_tiling_pattern(pattern, object, &pattern_matrix, false);
            }
            Pattern::Shading(pattern) => {
                bitmap_status.draw_shading_pattern(pattern, object, &pattern_matrix, false);
            }
        }

        let new_matrix = self.get_draw_matrix(&rect);
        let Some(mask_bitmap) =
            self.calculate_draw_image(&bitmap_device, dibbase, &new_matrix, &rect, matte_color)
        else {
            return;
        };

        bitmap.borrow_mut().multiply_alpha_mask(&mask_bitmap);
        let blend_type = self.blend_type;
        self.render_status
            .get_render_device_mut()
            .set_dibits_with_blend(&*bitmap, rect.left, rect.top, blend_type);
    }

    /// `CPDF_ImageRenderer::DrawMaskedImage`
    fn draw_masked_image(&mut self, dibbase: DibSource, mask: &DibSource, matte_color: u32) {
        let rect = self.get_draw_rect();
        if rect.is_empty() {
            return;
        }

        let Some(bitmap) = new_bitmap(rect.width(), rect.height(), DibFormat::Bgrx) else {
            return;
        };
        let Some(mut bitmap_device) =
            RenderDevice::create_for_bitmap(Rc::clone(&bitmap), None, false)
        else {
            return;
        };
        bitmap_device.clear(0xffff_ffff);

        let new_matrix = self.get_draw_matrix(&rect);
        self.draw_on_new_device(&mut bitmap_device, dibbase, 0, &new_matrix);
        let Some(mask_bitmap) = self.calculate_draw_image(
            &bitmap_device,
            Rc::clone(mask),
            &new_matrix,
            &rect,
            matte_color,
        ) else {
            return;
        };

        {
            let mut bitmap = bitmap.borrow_mut();
            bitmap.multiply_alpha_mask(&mask_bitmap);
            bitmap.multiply_alpha(self.alpha);
        }
        let blend_type = self.blend_type;
        self.render_status
            .get_render_device_mut()
            .set_dibits_with_blend(&*bitmap, rect.left, rect.top, blend_type);
    }

    /// `CPDF_ImageRenderer::StartDIBBase`, with `ContinueBlend` to the end.
    fn start_dib_base(&mut self, dibbase: DibSource) -> bool {
        if dibbase.bpp() > 1 {
            let image_size = (dibbase.bpp() / 8) as u64
                * u64::try_from(dibbase.width()).unwrap_or(0)
                * u64::try_from(dibbase.height()).unwrap_or(0);
            if image_size > HUGE_IMAGE_SIZE as u64 && !self.resample_options.halftone {
                self.resample_options.interpolate_bilinear = true;
            }
        }
        let device = self.render_status.get_render_device_mut();
        let result = device.start_dibits_with_blend(
            dibbase,
            self.alpha,
            self.fill_argb,
            &self.image_matrix,
            &self.resample_options,
            self.blend_type,
        );
        if result.result != DriverResult::Success {
            return false;
        }
        if let Some(mut continuation) = result.continuation {
            while device.continue_dibits(&mut *continuation, None) {}
        }
        true
    }

    /// `CPDF_ImageRenderer::StartBitmapAlpha`: draws the coverage of an
    /// image.
    fn start_bitmap_alpha(&mut self, dibbase: &DibSource) {
        let bitmap_alpha = fxsys_roundf(self.alpha * 255.0) as u32;
        let color = argb_encode(0xff, bitmap_alpha, bitmap_alpha, bitmap_alpha);
        if dibbase.is_opaque_image() {
            let mut path = Path::new();
            path.append_rect(0.0, 0.0, 1.0, 1.0);
            path.transform(&self.image_matrix);
            self.render_status.get_render_device_mut().draw_path(
                &path,
                None,
                None,
                color,
                0,
                &FillRenderOptions::winding_options(),
            );
            return;
        }

        let alpha_mask: DibSource = if dibbase.is_mask_format() {
            Rc::clone(dibbase)
        } else {
            let Some(alpha_mask) = dibbase.clone_alpha_mask() else {
                return;
            };
            Rc::new(alpha_mask)
        };
        if self.image_matrix.b.abs() >= 0.5 || self.image_matrix.c.abs() >= 0.5 {
            let (Some(alpha_mask), left, top) = alpha_mask.transform_to(&self.image_matrix) else {
                return;
            };
            self.render_status
                .get_render_device_mut()
                .set_bit_mask(&alpha_mask, left, top, color);
            return;
        }

        let Some((left, top, dest_width, dest_height)) = self
            .get_unit_rect()
            .and_then(|rect| self.get_dimensions_from_unit_rect(&rect))
        else {
            return;
        };
        self.render_status.get_render_device_mut().stretch_bit_mask(
            &*alpha_mask,
            left,
            top,
            dest_width,
            dest_height,
            color,
        );
    }

    /// `CPDF_ImageRenderer::GetUnitRect`
    fn get_unit_rect(&self) -> Option<Rect> {
        let rect = self.image_matrix.get_unit_rect().get_outer_rect();
        rect.valid().then_some(rect)
    }

    /// `CPDF_ImageRenderer::GetDimensionsFromUnitRect`: left, top, width and
    /// height; the sizes are negative for an image that is mirrored.
    fn get_dimensions_from_unit_rect(&self, rect: &Rect) -> Option<(i32, i32, i32, i32)> {
        debug_assert!(rect.valid());

        let mut dest_width = rect.width();
        let mut dest_height = rect.height();
        if is_image_value_too_big(dest_width) || is_image_value_too_big(dest_height) {
            return None;
        }

        if self.image_matrix.a < 0.0 {
            dest_width = -dest_width;
        }

        if self.image_matrix.d > 0.0 {
            dest_height = -dest_height;
        }

        let dest_left = if dest_width > 0 {
            rect.left
        } else {
            rect.right
        };
        let dest_top = if dest_height > 0 {
            rect.top
        } else {
            rect.bottom
        };
        if is_image_value_too_big(dest_left) || is_image_value_too_big(dest_top) {
            return None;
        }

        Some((dest_left, dest_top, dest_width, dest_height))
    }
}
