// Copyright 2020 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/render/cpdf_rendertiling.cpp, cpdf_rendertiling.h

//! `CPDF_RenderTiling`: paints with tiling patterns.

use std::rc::Rc;

use fxcrt::system::fxsys_roundf;
use fxcrt::{FloatRect, Matrix, PointF, Rect};
use fxge::device::{RenderDevice, StateRestorer};
use fxge::dib::{BlendMode, DIBitmap, DibFormat, ResampleOptions};
use page::form::Form;
use page::graphicstates::GraphicStates;
use page::pageobject::PageObjectType;
use page::tilingpattern::TilingPattern;

use crate::rendercontext::{RenderContext, RenderControl, area};
use crate::renderoptions::{ColorMode, Options, RenderOptions};
use crate::renderstatus::{PaintedObject, RenderStatus};
use crate::util::{new_bitmap, try_cast_int};

/// More tiles than this, and than four for each pixel, are not drawn.
const MAX_TILES: u64 = 1 << 23;

/// `CPDF_RenderTiling::DrawPatternBitmap`: one cell of the pattern as a
/// bitmap, a mask if the pattern has no colours.
fn draw_pattern_bitmap(
    context: &RenderContext<'_>,
    pattern: &TilingPattern,
    pattern_form: &Form,
    object2device: &Matrix,
    width: i32,
    height: i32,
    draw_options: &Options,
) -> Option<DIBitmap> {
    let format = if pattern.colored() {
        DibFormat::Bgra
    } else {
        DibFormat::Mask8bpp
    };
    let bitmap = new_bitmap(width, height, format)?;
    let mut bitmap_device = RenderDevice::create_for_bitmap(Rc::clone(&bitmap), None, false)?;
    bitmap_device.set_group_knockout(true);
    let cell_bbox = pattern
        .base()
        .pattern_to_form()
        .transform_rect(&pattern.bbox());
    let cell_bbox = object2device.transform_rect(&cell_bbox);
    let bitmap_rect = FloatRect::new(0.0, 0.0, width as f32, height as f32);
    let mut adjust = Matrix::IDENTITY;
    adjust.match_rect(&bitmap_rect, &cell_bbox);

    let pattern2bitmap = *object2device * adjust;
    let mut options = RenderOptions::new();
    if !pattern.colored() {
        options.set_color_mode(ColorMode::Alpha);
    }

    *options.get_options_mut() = *draw_options;
    options.get_options_mut().force_halftone = true;

    let mut pattern_context = RenderContext::new(
        Rc::clone(context.get_document()),
        None,
        context.get_page(),
        context.control(),
    );
    pattern_context.append_layer(pattern_form, &pattern2bitmap);
    pattern_context.render(&mut bitmap_device, Some(&options), None);

    drop(bitmap_device);
    Some(bitmap.take())
}

/// `CPDF_RenderTiling::Draw`: paints the pattern on the device, or returns a
/// bitmap of the part `clip_box` that is still to be drawn.
pub(crate) fn draw(
    render_status: &mut RenderStatus<'_>,
    page_obj: PaintedObject<'_>,
    pattern: &TilingPattern,
    pattern_form: &Form,
    object2device: &Matrix,
    clip_box: &Rect,
    stroke: bool,
) -> Option<DIBitmap> {
    let pattern2device = *pattern.base().pattern_to_form() * *object2device;

    let bbox = pattern.bbox();
    let cell_bbox = pattern2device.transform_rect(&bbox);
    // Validate the float fit into the int.
    let height = try_cast_int(cell_bbox.height().ceil())?.max(1);
    let width = try_cast_int(cell_bbox.width().ceil())?.max(1);

    let x_step = pattern.x_step();
    let y_step = pattern.y_step();
    if !x_step.is_finite() || !y_step.is_finite() || x_step == 0.0 || y_step == 0.0 {
        return None;
    }

    let clip_box_p = pattern2device
        .get_inverse()
        .transform_rect(&FloatRect::from_rect(clip_box));
    let mut min_col = try_cast_int(((clip_box_p.left - bbox.right) / x_step).ceil())?;
    let mut max_col = try_cast_int(((clip_box_p.right - bbox.left) / x_step).floor())?;
    let mut min_row = try_cast_int(((clip_box_p.bottom - bbox.top) / y_step).ceil())?;
    let mut max_row = try_cast_int(((clip_box_p.top - bbox.bottom) / y_step).floor())?;

    // Make sure we can fit the needed width * height into an int.
    if height > i32::MAX / width {
        return None;
    }

    let context = render_status.get_context();
    let control = context.control();
    let options = render_status.get_render_options().clone();
    if width > clip_box.width()
        || height > clip_box.height()
        || width * height > clip_box.width().wrapping_mul(clip_box.height())
    {
        let mut states = None;
        if !pattern.colored() {
            states = Some(RenderStatus::clone_obj_states(
                page_obj.base().graphic_states(),
                stroke,
            ));
        } else if page_obj.get_type() == PageObjectType::Path {
            let mut path_states = GraphicStates::new();
            path_states.set_default_states();
            path_states
                .mutable_general_state()
                .set_fill_alpha(page_obj.base().general_state().get_fill_alpha());
            states = Some(path_states);
        }

        let form_resource = pattern_form.get_dict().get_dict_for("Resources");
        let initial_states = render_status.initial_states().clone();
        let drop_objects = render_status.get_drop_objects();
        for col in min_col..=max_col {
            for row in min_row..=max_row {
                if !control.go_on(RenderControl::COST_OF_OBJECT) {
                    return None;
                }
                let original =
                    pattern2device.transform(PointF::new(col as f32 * x_step, row as f32 * y_step));
                let mut matrix = *object2device;
                matrix.translate(original.x - pattern2device.e, original.y - pattern2device.f);
                let mut restorer = StateRestorer::new(render_status.get_render_device_mut());
                let mut status = RenderStatus::new(context, &mut restorer);
                status.set_options(options.clone());
                status.set_transparency(*pattern_form.get_transparency());
                status.set_form_resource(form_resource.clone());
                status.set_drop_objects(drop_objects);
                status.initialize(Some(&initial_states), states.as_ref());
                status.render_object_list(pattern_form, &matrix);
            }
        }
        return None;
    }

    let aligned = bbox.left == 0.0
        && bbox.bottom == 0.0
        && bbox.right == x_step
        && bbox.top == y_step
        && (pattern2device.is_scaled() || pattern2device.is_90_rotated());
    let orig_x = fxsys_roundf(pattern2device.e);
    let orig_y = fxsys_roundf(pattern2device.f);
    if aligned {
        min_col = clip_box.left.wrapping_sub(orig_x) / width;
        if clip_box.left < orig_x {
            min_col -= 1;
        }

        max_col = clip_box.right.wrapping_sub(orig_x) / width;
        if clip_box.right <= orig_x {
            max_col -= 1;
        }

        min_row = clip_box.top.wrapping_sub(orig_y) / height;
        if clip_box.top < orig_y {
            min_row -= 1;
        }

        max_row = clip_box.bottom.wrapping_sub(orig_y) / height;
        if clip_box.bottom <= orig_y {
            max_row -= 1;
        }
    }
    let left_offset = cell_bbox.left - pattern2device.e;
    let top_offset = cell_bbox.bottom - pattern2device.f;
    let draw_bitmap = |width, height| {
        draw_pattern_bitmap(
            context,
            pattern,
            pattern_form,
            object2device,
            width,
            height,
            options.get_options(),
        )
    };
    let mut pattern_bitmap = if width * height < 16 {
        draw_bitmap(8, 8)?.stretch_to(width, height, &ResampleOptions::new(), None)?
    } else {
        draw_bitmap(width, height)?
    };

    if options.color_mode_is(ColorMode::Gray) {
        pattern_bitmap.convert_color_scale(/*is_white_on_black=*/ false);
    }

    let fill_argb = render_status.get_fill_argb(page_obj.base(), page_obj.get_type());
    let mut screen = DIBitmap::with_size(clip_box.width(), clip_box.height(), DibFormat::Bgra)?;

    let screen_rect = Rect::new(0, 0, clip_box.width(), clip_box.height());

    // Not in PDFium, which draws for minutes, or years, when the steps are a
    // tiny part of a pixel: such a pattern is left out.
    let count = |min: i32, max: i32| (i64::from(max) - i64::from(min) + 1).max(0) as u64;
    let tiles = count(min_col, max_col).saturating_mul(count(min_row, max_row));
    if tiles > MAX_TILES.saturating_add(area(&screen_rect).saturating_mul(4)) {
        return None;
    }

    for col in min_col..=max_col {
        if !control.go_on(0) {
            return None;
        }
        for row in min_row..=max_row {
            let (start_x, start_y) = if aligned {
                (
                    orig_x
                        .wrapping_add(col.wrapping_mul(width))
                        .wrapping_sub(clip_box.left),
                    orig_y
                        .wrapping_add(row.wrapping_mul(height))
                        .wrapping_sub(clip_box.top),
                )
            } else {
                let original =
                    pattern2device.transform(PointF::new(col as f32 * x_step, row as f32 * y_step));
                (
                    fxsys_roundf(original.x + left_offset).checked_sub(clip_box.left)?,
                    fxsys_roundf(original.y + top_offset).checked_sub(clip_box.top)?,
                )
            };
            let mut tile_rect = Rect::new(
                start_x,
                start_y,
                start_x.saturating_add(width),
                start_y.saturating_add(height),
            );
            tile_rect.intersect(&screen_rect);
            if !control.spend(16 + area(&tile_rect) * 4) {
                return None;
            }
            if width == 1 && height == 1 {
                if start_x < 0
                    || start_x >= clip_box.width()
                    || start_y < 0
                    || start_y >= clip_box.height()
                {
                    continue;
                }
                let src = pattern_bitmap.scanline(0);
                let start = start_x as usize * 4;
                let dest = &mut screen.writable_scanline(start_y)[start..start + 4];
                if pattern.colored() {
                    dest.copy_from_slice(&src[..4]);
                } else {
                    let argb = (u32::from(src[0]) << 24) | (fill_argb & 0xff_ffff);
                    dest.copy_from_slice(&argb.to_le_bytes());
                }
            } else if pattern.colored() {
                screen.composite_bitmap_simple(
                    start_x,
                    start_y,
                    width,
                    height,
                    &pattern_bitmap,
                    0,
                    0,
                    BlendMode::Normal,
                );
            } else {
                screen.composite_mask_simple(
                    start_x,
                    start_y,
                    width,
                    height,
                    &pattern_bitmap,
                    fill_argb,
                    0,
                    0,
                    BlendMode::Normal,
                );
            }
        }
    }
    Some(screen)
}
