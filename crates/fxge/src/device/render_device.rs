// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/cfx_renderdevice.cpp, cfx_renderdevice.h
// (and CFX_RenderDevice::AttachAggImpl of core/fxge/agg/cfx_agg_devicedriver.cpp)

//! `CFX_RenderDevice`: what the page renderer draws on. It keeps the clip
//! box, handles the special cases of path drawing (rectangles, hairlines,
//! paths without area, fill and stroke together) and hands everything else
//! to its driver.
//!
//! The text entry points are in the module `text_render`.

use std::ops::{Deref, DerefMut};
use std::rc::Rc;

use fxcrt::{FloatRect, Matrix, PointF, Rect};

use super::driver::{Continuation, DeviceType, RenderDeviceDriver, StartResult};
use crate::agg_driver::AggDeviceDriver;
use crate::color::Color;
use crate::dib::dibbase::PLATFORM_RGB_FORMAT;
use crate::dib::{
    BitmapRef, BlendMode, ColorRef, DIBBase, DIBitmap, DibFormat, DibSource, ResampleOptions,
    argb_encode, fxargb_a,
};
use crate::fill_render_options::{FillRenderOptions, FillType};
use crate::graphstate::GraphStateData;
use crate::path::{Path, PathPoint, PathPointType};
use crate::pause::PauseIndicator;

/// `BorderStyle`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BorderStyle {
    Solid,
    Dash,
    Beveled,
    Inset,
    Underline,
}

/// `pdfium::ClampCeil<int>`: the ceiling, saturated to the range of `int`
/// (0 for a NaN), which is what `as` does.
fn clamp_ceil(value: f32) -> i32 {
    value.ceil() as i32
}

/// `CheckSimpleLinePath`: whether the path is a 3-point path that draws
/// A->B->A and forms a zero area, or a 2-point path which draws A->B.
fn check_simple_line_path(
    points: &[PathPoint],
    matrix: Option<&Matrix>,
    adjust: bool,
    new_path: &mut Path,
    thin: &mut bool,
    set_identity: &mut bool,
) -> bool {
    if points.len() != 2 && points.len() != 3 {
        return false;
    }

    if points[0].type_ != PathPointType::Move
        || points[1].type_ != PathPointType::Line
        || (points.len() == 3
            && (points[2].type_ != PathPointType::Line || points[0].point != points[2].point))
    {
        return false;
    }

    // A special case that all points are identical, zero area is formed and no
    // thin line needs to be drawn.
    if points[0].point == points[1].point {
        return true;
    }

    for path_point in &points[..2] {
        let mut point = path_point.point;
        if adjust {
            if let Some(matrix) = matrix {
                point = matrix.transform(point);
            }
            // `pdfium::saturated_cast<int>`
            point = PointF::new((point.x as i32) as f32 + 0.5, (point.y as i32) as f32 + 0.5);
        }
        new_path.append_point(point, path_point.type_);
    }
    if adjust && matrix.is_some() {
        *set_identity = true;
    }

    *thin = true;
    true
}

/// `CheckPalindromicPath`: whether `points` is palindromic and forms zero
/// area.
fn check_palindromic_path(points: &[PathPoint], new_path: &mut Path, thin: &mut bool) -> bool {
    if points.len() <= 3 || points.len().is_multiple_of(2) {
        return false;
    }

    let mid = points.len() / 2;
    let mut temp_path = Path::new();
    for i in 0..mid {
        let left = &points[mid - i - 1];
        let right = &points[mid + i + 1];
        let zero_area = left.point == right.point
            && left.type_ != PathPointType::Bezier
            && right.type_ != PathPointType::Bezier;
        if !zero_area {
            return false;
        }

        temp_path.append_point(points[mid - i].point, PathPointType::Move);
        temp_path.append_point(left.point, PathPointType::Line);
    }

    new_path.append(&temp_path, None);
    *thin = true;
    true
}

/// `IsFoldingVerticalLine`
fn is_folding_vertical_line(a: PointF, b: PointF, c: PointF) -> bool {
    a.x == b.x && b.x == c.x && (b.y - a.y) * (b.y - c.y) > 0.0
}

/// `IsFoldingHorizontalLine`
fn is_folding_horizontal_line(a: PointF, b: PointF, c: PointF) -> bool {
    a.y == b.y && b.y == c.y && (b.x - a.x) * (b.x - c.x) > 0.0
}

/// `IsFoldingDiagonalLine`
fn is_folding_diagonal_line(a: PointF, b: PointF, c: PointF) -> bool {
    a.x != b.x
        && c.x != b.x
        && a.y != b.y
        && c.y != b.y
        && (a.y - b.y) * (c.x - b.x) == (c.y - b.y) * (a.x - b.x)
}

/// `GetZeroAreaPath`: the lines to stroke instead of a sub path that has no
/// area (a line there and back, a spike). `thin` says that they stand for
/// something thinner than a pixel, `set_identity` that the points were
/// already brought to device space.
fn get_zero_area_path(
    points: &[PathPoint],
    matrix: Option<&Matrix>,
    adjust: bool,
    new_path: &mut Path,
    thin: &mut bool,
    set_identity: &mut bool,
) -> bool {
    *set_identity = false;

    if points.len() < 2 {
        return false;
    }

    if check_simple_line_path(points, matrix, adjust, new_path, thin, set_identity) {
        return true;
    }

    if check_palindromic_path(points, new_path, thin) {
        return true;
    }

    let mut i = 0;
    while i < points.len() {
        let point_type = points[i].type_;
        if point_type == PathPointType::Move {
            i += 1;
            continue;
        }

        if point_type == PathPointType::Bezier {
            i += 3;
            continue;
        }

        let next_index = (i + 1) % points.len();
        let next = &points[next_index];
        if next.type_ != PathPointType::Line {
            i += 1;
            continue;
        }

        // A line can only be first in a sub path that does not start with a
        // move. The original asserts that it does not happen and then reads
        // the point before the first one; such a line is passed over here.
        let Some(prev_index) = i.checked_sub(1) else {
            i += 1;
            continue;
        };
        let prev = &points[prev_index];
        let cur = &points[i];
        if is_folding_vertical_line(prev.point, cur.point, next.point) {
            let use_prev = (cur.point.y - prev.point.y).abs() < (cur.point.y - next.point.y).abs();
            let start = if use_prev { prev } else { cur };
            let end = if use_prev { cur } else { next };
            new_path.append_point(start.point, PathPointType::Move);
            new_path.append_point(end.point, PathPointType::Line);
            i += 1;
            continue;
        }

        if is_folding_horizontal_line(prev.point, cur.point, next.point)
            || is_folding_diagonal_line(prev.point, cur.point, next.point)
        {
            let use_prev = (cur.point.x - prev.point.x).abs() < (cur.point.x - next.point.x).abs();
            let start = if use_prev { prev } else { cur };
            let end = if use_prev { cur } else { next };
            new_path.append_point(start.point, PathPointType::Move);
            new_path.append_point(end.point, PathPointType::Line);
        }
        i += 1;
    }

    let new_path_size = new_path.points().len();
    if points.len() > 3 && new_path_size > 0 {
        *thin = true;
    }
    new_path_size != 0
}

/// `GetCreateCompatibleBitmapFormat`. `use_argb_premul` only matters with
/// Skia.
pub(crate) fn get_create_compatible_bitmap_format(
    bytemask_output: bool,
    alpha_output: bool,
    _use_argb_premul: bool,
) -> DibFormat {
    if bytemask_output {
        return DibFormat::Mask8bpp;
    }
    if alpha_output {
        return DibFormat::Bgra;
    }
    PLATFORM_RGB_FORMAT
}

/// `CFX_RenderDevice`
pub struct RenderDevice {
    bitmap: Option<BitmapRef>,
    width: i32,
    height: i32,
    bpp: i32,
    render_cap_get_bits: bool,
    render_cap_alpha_image: bool,
    render_cap_blend_mode: bool,
    render_cap_soft_clip: bool,
    render_cap_alpha_output: bool,
    render_cap_bytemask_output: bool,
    group_knockout: bool,
    device_type: DeviceType,
    clip_box: Rect,
    // Never absent: the constructor is private in the original as well, and
    // both ways of making a device set the driver.
    device_driver: Box<dyn RenderDeviceDriver>,
}

/// `CFX_RenderDevice::StateRestorer`: saves the state of the device when it
/// is made and restores it when it goes away. The device is used through it
/// meanwhile.
pub struct StateRestorer<'a> {
    device: &'a mut RenderDevice,
}

impl<'a> StateRestorer<'a> {
    /// `StateRestorer::StateRestorer`
    pub fn new(device: &'a mut RenderDevice) -> Self {
        device.save_state();
        Self { device }
    }
}

impl Deref for StateRestorer<'_> {
    type Target = RenderDevice;

    fn deref(&self) -> &RenderDevice {
        self.device
    }
}

impl DerefMut for StateRestorer<'_> {
    fn deref_mut(&mut self) -> &mut RenderDevice {
        self.device
    }
}

impl Drop for StateRestorer<'_> {
    /// `StateRestorer::~StateRestorer`
    fn drop(&mut self) {
        self.device.restore_state(false);
    }
}

impl Drop for RenderDevice {
    /// `CFX_RenderDevice::~CFX_RenderDevice`
    fn drop(&mut self) {
        self.restore_state(false);
    }
}

impl RenderDevice {
    /// `SetDeviceDriver` and `InitDeviceInfo`, for a device that is being
    /// made.
    fn with_driver(bitmap: Option<BitmapRef>, device_driver: Box<dyn RenderDeviceDriver>) -> Self {
        Self {
            bitmap,
            width: device_driver.get_pixel_width(),
            height: device_driver.get_pixel_height(),
            bpp: device_driver.get_bits_per_pixel(),
            render_cap_get_bits: device_driver.render_cap_get_bits(),
            render_cap_alpha_image: device_driver.render_cap_alpha_image(),
            render_cap_blend_mode: device_driver.render_cap_blend_mode(),
            render_cap_soft_clip: device_driver.render_cap_soft_clip(),
            render_cap_alpha_output: device_driver.render_cap_alpha_output(),
            render_cap_bytemask_output: device_driver.render_cap_byte_mask_output(),
            group_knockout: false,
            device_type: device_driver.get_device_type(),
            clip_box: device_driver.get_clip_box(),
            device_driver,
        }
    }

    /// `CreateForBitmap`: a device that draws into `bitmap` with the AGG
    /// driver (`Attach`, `AttachAggImpl`).
    pub fn create_for_bitmap(
        bitmap: BitmapRef,
        backdrop_bitmap: Option<BitmapRef>,
        rgb_byte_order: bool,
    ) -> Option<RenderDevice> {
        // The AGG driver cannot draw into a bitmap of one bit per pixel (a
        // CHECK in its constructor), nor into one that somebody is writing
        // at this moment; no device is made for one.
        if bitmap.try_borrow().map_or(true, |bitmap| bitmap.bpp() == 1) {
            return None;
        }
        let driver = AggDeviceDriver::new(Rc::clone(&bitmap), rgb_byte_order, backdrop_bitmap);
        Some(Self::with_driver(Some(bitmap), Box::new(driver)))
    }

    /// `CreateWithDriver`
    pub fn create_with_driver(driver: Option<Box<dyn RenderDeviceDriver>>) -> Option<RenderDevice> {
        Some(Self::with_driver(None, driver?))
    }

    /// `GetFlipMatrix`
    pub fn get_flip_matrix(width: f32, height: f32, left: f32, top: f32) -> Matrix {
        Matrix::new(width, 0.0, 0.0, -height, left, top + height)
    }

    /// `Clear`
    pub fn clear(&mut self, color: u32) {
        self.device_driver.clear(color);
    }

    /// `CanUseARGBPremul`: only with Skia.
    pub fn can_use_argb_premul(&self) -> bool {
        false
    }

    /// `SaveState`
    pub fn save_state(&mut self) {
        self.device_driver.save_state();
    }

    /// `RestoreState`
    pub fn restore_state(&mut self, keep_saved: bool) {
        self.device_driver.restore_state(keep_saved);
        self.update_clip_box();
    }

    /// `GetWidth`
    pub fn get_width(&self) -> i32 {
        self.width
    }

    /// `GetHeight`
    pub fn get_height(&self) -> i32 {
        self.height
    }

    /// `GetDeviceType`
    pub fn get_device_type(&self) -> DeviceType {
        self.device_type
    }

    /// `RenderCapGetBits`
    pub fn render_cap_get_bits(&self) -> bool {
        self.render_cap_get_bits
    }

    /// `RenderCapBlendMode`
    pub fn render_cap_blend_mode(&self) -> bool {
        self.render_cap_blend_mode
    }

    /// `RenderCapSoftClip`
    pub fn render_cap_soft_clip(&self) -> bool {
        self.render_cap_soft_clip
    }

    /// `RenderCapAlphaOutput`
    pub fn render_cap_alpha_output(&self) -> bool {
        self.render_cap_alpha_output
    }

    /// `render_cap_alpha_image_`, which the original keeps private. For the
    /// text entry points, which live in another module here.
    #[allow(dead_code)]
    pub(crate) fn render_cap_alpha_image(&self) -> bool {
        self.render_cap_alpha_image
    }

    /// `render_cap_bytemask_output_`, which the original keeps private. For
    /// the text entry points, which live in another module here.
    pub(crate) fn render_cap_bytemask_output(&self) -> bool {
        self.render_cap_bytemask_output
    }

    /// `bpp_`, which the original keeps private. For the text entry points,
    /// which live in another module here.
    pub(crate) fn bpp(&self) -> i32 {
        self.bpp
    }

    /// `group_knockout_`, which the original keeps private. For the text
    /// entry points, which live in another module here.
    #[allow(dead_code)]
    pub(crate) fn group_knockout(&self) -> bool {
        self.group_knockout
    }

    /// `GetBitmap`: the bitmap of a device made with
    /// [`create_for_bitmap`](Self::create_for_bitmap).
    pub fn get_bitmap(&self) -> Option<BitmapRef> {
        self.bitmap.clone()
    }

    /// `GetDeviceDriver`
    pub fn get_device_driver(&self) -> &dyn RenderDeviceDriver {
        &*self.device_driver
    }

    /// `GetDeviceDriver`, to call the driver.
    pub fn get_device_driver_mut(&mut self) -> &mut dyn RenderDeviceDriver {
        &mut *self.device_driver
    }

    /// `CreateCompatibleBitmap`: makes `dib` a bitmap of the format this
    /// device puts out.
    #[must_use]
    pub fn create_compatible_bitmap(&self, dib: &mut DIBitmap, width: i32, height: i32) -> bool {
        dib.create(
            width,
            height,
            get_create_compatible_bitmap_format(
                self.render_cap_bytemask_output,
                self.render_cap_alpha_output,
                self.can_use_argb_premul(),
            ),
        )
    }

    /// `GetClipBox`
    pub fn get_clip_box(&self) -> &Rect {
        &self.clip_box
    }

    /// `SetBaseClip`
    pub fn set_base_clip(&mut self, rect: &Rect) {
        self.device_driver.set_base_clip(rect);
    }

    /// `SetClip_PathFill`
    pub fn set_clip_path_fill(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        fill_options: &FillRenderOptions,
    ) -> bool {
        if !self
            .device_driver
            .set_clip_path_fill(path, object2device, fill_options)
        {
            return false;
        }

        self.update_clip_box();
        true
    }

    /// `SetClip_PathStroke`
    pub fn set_clip_path_stroke(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        graph_state: Option<&GraphStateData>,
    ) -> bool {
        if !self
            .device_driver
            .set_clip_path_stroke(path, object2device, graph_state)
        {
            return false;
        }

        self.update_clip_box();
        true
    }

    /// `SetClip_Rect`
    pub fn set_clip_rect(&mut self, rect: &Rect) -> bool {
        let mut path = Path::new();
        path.append_rect(
            rect.left as f32,
            rect.bottom as f32,
            rect.right as f32,
            rect.top as f32,
        );
        if !self.set_clip_path_fill(&path, None, &FillRenderOptions::winding_options()) {
            return false;
        }

        self.update_clip_box();
        true
    }

    /// `UpdateClipBox`
    pub(crate) fn update_clip_box(&mut self) {
        self.clip_box = self.device_driver.get_clip_box();
    }

    /// `DrawPath`
    pub fn draw_path(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        graph_state: Option<&GraphStateData>,
        fill_color: u32,
        stroke_color: u32,
        fill_options: &FillRenderOptions,
    ) -> bool {
        let fill = fill_options.fill_type != FillType::NoFill;
        let fill_alpha: u8 = if fill { fxargb_a(fill_color) } else { 0 };
        let stroke_alpha: u8 = if graph_state.is_some() {
            fxargb_a(stroke_color)
        } else {
            0
        };
        let points = path.points();
        if stroke_alpha == 0 && points.len() == 2 {
            let mut pos1 = points[0].point;
            let mut pos2 = points[1].point;
            if let Some(object2device) = object2device {
                pos1 = object2device.transform(pos1);
                pos2 = object2device.transform(pos2);
            }
            self.draw_cosmetic_line(pos1, pos2, fill_color, fill_options);
            return true;
        }

        if stroke_alpha == 0
            && !fill_options.rect_aa
            && let Some(rect_f) = path.get_rect(object2device)
        {
            let mut rect_i = rect_f.get_outer_rect();

            // Depending on the top/bottom, left/right values of the rect it's
            // possible to overflow the Width() and Height() calculations. Check that
            // the rect will have valid dimension before continuing.
            if !rect_i.valid() {
                return false;
            }

            let mut width = clamp_ceil(rect_f.right - rect_f.left);
            if width < 1 {
                width = 1;
                if rect_i.left == rect_i.right {
                    let Some(right) = rect_i.right.checked_add(1) else {
                        return false;
                    };
                    rect_i.right = right;
                }
            }
            let mut height = clamp_ceil(rect_f.top - rect_f.bottom);
            if height < 1 {
                height = 1;
                if rect_i.bottom == rect_i.top {
                    let Some(bottom) = rect_i.bottom.checked_add(1) else {
                        return false;
                    };
                    rect_i.bottom = bottom;
                }
            }
            if rect_i.width() > width {
                if rect_f.left - rect_i.left as f32 > rect_i.right as f32 - rect_f.right {
                    let Some(left) = rect_i.left.checked_add(1) else {
                        return false;
                    };
                    rect_i.left = left;
                } else {
                    let Some(right) = rect_i.right.checked_sub(1) else {
                        return false;
                    };
                    rect_i.right = right;
                }
            }
            if rect_i.height() > height {
                if rect_f.top - rect_i.top as f32 > rect_i.bottom as f32 - rect_f.bottom {
                    let Some(top) = rect_i.top.checked_add(1) else {
                        return false;
                    };
                    rect_i.top = top;
                } else {
                    let Some(bottom) = rect_i.bottom.checked_sub(1) else {
                        return false;
                    };
                    rect_i.bottom = bottom;
                }
            }
            if self.fill_rect(&rect_i, fill_color) {
                return true;
            }
        }

        if fill && stroke_alpha == 0 && !fill_options.stroke && !fill_options.text_mode {
            let adjust = self.device_driver.get_driver_type() != 0;
            let mut sub_path: Vec<PathPoint> = Vec::new();
            let mut i = 0;
            while i < points.len() {
                match points[i].type_ {
                    PathPointType::Move => {
                        // Process the existing sub path.
                        self.draw_zero_area_path(
                            &sub_path,
                            object2device,
                            adjust,
                            fill_options.aliased_path,
                            fill_color,
                            fill_alpha,
                        );
                        sub_path.clear();

                        // Start forming the next sub path.
                        sub_path.push(points[i]);
                    }
                    PathPointType::Bezier => {
                        // The curve and its two other points. The original
                        // reads them without looking whether they exist (a
                        // crash for a path that ends in half a curve); what
                        // is there is taken here.
                        let end = (i + 3).min(points.len());
                        sub_path.extend_from_slice(&points[i..end]);
                        i += 2;
                    }
                    PathPointType::Line => sub_path.push(points[i]),
                }
                i += 1;
            }
            // Process the last sub paths.
            self.draw_zero_area_path(
                &sub_path,
                object2device,
                adjust,
                fill_options.aliased_path,
                fill_color,
                fill_alpha,
            );
        }

        if fill && fill_alpha != 0 && stroke_alpha < 0xff && fill_options.stroke {
            return self.draw_fill_stroke_path(
                path,
                object2device,
                graph_state,
                fill_color,
                stroke_color,
                fill_options,
            );
        }
        self.device_driver.draw_path(
            path,
            object2device,
            graph_state,
            fill_color,
            stroke_color,
            self.group_knockout,
            fill_options,
        )
    }

    /// `DrawFillStrokePath`: a path that is filled and stroked with a
    /// transparent stroke is drawn as a knockout group into a bitmap of its
    /// own, over a copy of what the device shows there, and the bitmap put
    /// back.
    fn draw_fill_stroke_path(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        graph_state: Option<&GraphStateData>,
        fill_color: u32,
        stroke_color: u32,
        fill_options: &FillRenderOptions,
    ) -> bool {
        if !self.render_cap_get_bits {
            return false;
        }
        let mut bbox = match graph_state {
            Some(graph_state) => path.get_bounding_box_for_stroke_path(
                graph_state.line_width(),
                graph_state.miter_limit(),
            ),
            None => path.get_bounding_box(),
        };
        if let Some(object2device) = object2device {
            bbox = object2device.transform_rect(&bbox);
        }

        let rect = bbox.get_outer_rect();
        if !rect.valid() {
            return false;
        }

        let mut bitmap = DIBitmap::new();
        let mut backdrop = DIBitmap::new();
        if !self.create_compatible_bitmap(&mut bitmap, rect.width(), rect.height()) {
            return false;
        }

        if bitmap.is_alpha_format() {
            let _ = backdrop.copy(bitmap.as_dib());
        } else {
            if !self
                .device_driver
                .get_dibits(&mut bitmap, rect.left, rect.top)
            {
                return false;
            }
            let _ = backdrop.copy(bitmap.as_dib());
        }
        let bitmap: BitmapRef = Rc::new(std::cell::RefCell::new(bitmap));
        let backdrop: BitmapRef = Rc::new(std::cell::RefCell::new(backdrop));
        let Some(mut bitmap_device) =
            RenderDevice::create_for_bitmap(Rc::clone(&bitmap), Some(backdrop), false)
        else {
            return false;
        };

        let mut matrix = object2device.copied().unwrap_or_default();
        // `Translate(int32_t, int32_t)`
        matrix.translate(
            rect.left.wrapping_neg() as f32,
            rect.top.wrapping_neg() as f32,
        );
        if !bitmap_device.get_device_driver_mut().draw_path(
            path,
            Some(&matrix),
            graph_state,
            fill_color,
            stroke_color,
            /*group_knockout=*/ true,
            fill_options,
        ) {
            return false;
        }
        let src_rect = Rect::new(0, 0, rect.width(), rect.height());
        self.device_driver.set_dibits(
            &*bitmap,
            /*color=*/ 0,
            &src_rect,
            rect.left,
            rect.top,
            BlendMode::Normal,
        )
    }

    /// `FillRect`. What the original does when the driver cannot fill the
    /// rectangle is for Windows only; elsewhere it insists (`CHECK`) that
    /// such a driver cannot read its pixels back either, and fails.
    pub fn fill_rect(&mut self, rect: &Rect, fill_color: u32) -> bool {
        self.device_driver.fill_rect(rect, fill_color)
    }

    /// `DrawCosmeticLine`
    fn draw_cosmetic_line(
        &mut self,
        pt_move_to: PointF,
        pt_line_to: PointF,
        color: u32,
        fill_options: &FillRenderOptions,
    ) -> bool {
        if color >= 0xff00_0000
            && self
                .device_driver
                .draw_cosmetic_line(pt_move_to, pt_line_to, color)
        {
            return true;
        }

        let graph_state = GraphStateData::default();
        let mut path = Path::new();
        path.append_point(pt_move_to, PathPointType::Move);
        path.append_point(pt_line_to, PathPointType::Line);
        self.device_driver.draw_path(
            &path,
            None,
            Some(&graph_state),
            0,
            color,
            self.group_knockout,
            fill_options,
        )
    }

    /// `DrawZeroAreaPath`: strokes with a hairline what a sub path without
    /// area would otherwise not show.
    fn draw_zero_area_path(
        &mut self,
        path: &[PathPoint],
        matrix: Option<&Matrix>,
        adjust: bool,
        aliased_path: bool,
        fill_color: u32,
        fill_alpha: u8,
    ) {
        if path.is_empty() {
            return;
        }

        let mut new_path = Path::new();
        let mut thin = false;
        let mut set_identity = false;

        if !get_zero_area_path(
            path,
            matrix,
            adjust,
            &mut new_path,
            &mut thin,
            &mut set_identity,
        ) {
            return;
        }

        let mut graph_state = GraphStateData::default();
        graph_state.set_line_width(0.0);

        let mut stroke_color = fill_color;
        if thin {
            stroke_color = ((u32::from(fill_alpha) >> 2) << 24) | (stroke_color & 0x00ff_ffff);
        }

        let new_matrix = matrix.filter(|matrix| !matrix.is_identity() && !set_identity);

        let path_options = FillRenderOptions {
            zero_area: true,
            aliased_path,
            ..FillRenderOptions::default()
        };

        self.device_driver.draw_path(
            &new_path,
            new_matrix,
            Some(&graph_state),
            0,
            stroke_color,
            self.group_knockout,
            &path_options,
        );
    }

    /// `GetDIBits`: copies what the device shows at (`left`, `top`) into
    /// `bitmap`.
    pub fn get_dibits(&self, bitmap: &mut DIBitmap, left: i32, top: i32) -> bool {
        self.render_cap_get_bits && self.device_driver.get_dibits(bitmap, left, top)
    }

    /// `SetDIBits`
    pub fn set_dibits(&mut self, bitmap: &dyn DIBBase, left: i32, top: i32) -> bool {
        self.set_dibits_with_blend(bitmap, left, top, BlendMode::Normal)
    }

    /// `GetBackDrop`
    pub fn get_back_drop(&self) -> Option<BitmapRef> {
        self.device_driver.get_back_drop()
    }

    /// `SetDIBitsWithBlend`. `bitmap` is not a mask.
    pub fn set_dibits_with_blend(
        &mut self,
        bitmap: &dyn DIBBase,
        left: i32,
        top: i32,
        blend_mode: BlendMode,
    ) -> bool {
        let mut dest_rect = Rect::new(
            left,
            top,
            left.wrapping_add(bitmap.width()),
            top.wrapping_add(bitmap.height()),
        );
        dest_rect.intersect(&self.clip_box);
        if dest_rect.is_empty() {
            return true;
        }

        let src_rect = Rect::new(
            dest_rect.left.wrapping_sub(left),
            dest_rect.top.wrapping_sub(top),
            dest_rect
                .left
                .wrapping_sub(left)
                .wrapping_add(dest_rect.width()),
            dest_rect
                .top
                .wrapping_sub(top)
                .wrapping_add(dest_rect.height()),
        );
        if (blend_mode == BlendMode::Normal || self.render_cap_blend_mode)
            && (!bitmap.is_alpha_format() || self.render_cap_alpha_image)
        {
            return self.device_driver.set_dibits(
                bitmap,
                /*color=*/ 0,
                &src_rect,
                dest_rect.left,
                dest_rect.top,
                blend_mode,
            );
        }
        if !self.render_cap_get_bits {
            return false;
        }

        let bg_pixel_width = dest_rect.width();
        let bg_pixel_height = dest_rect.height();
        let mut background = DIBitmap::new();
        if !background.create(bg_pixel_width, bg_pixel_height, DibFormat::Bgrx) {
            return false;
        }

        if !self
            .device_driver
            .get_dibits(&mut background, dest_rect.left, dest_rect.top)
        {
            return false;
        }

        if !background.composite_bitmap_simple(
            0,
            0,
            bg_pixel_width,
            bg_pixel_height,
            bitmap,
            src_rect.left,
            src_rect.top,
            blend_mode,
        ) {
            return false;
        }
        let rect = Rect::new(0, 0, bg_pixel_width, bg_pixel_height);
        self.device_driver.set_dibits(
            background.as_dib(),
            /*color=*/ 0,
            &rect,
            dest_rect.left,
            dest_rect.top,
            BlendMode::Normal,
        )
    }

    /// `StretchDIBits`
    pub fn stretch_dibits(
        &mut self,
        bitmap: &dyn DIBBase,
        left: i32,
        top: i32,
        dest_width: i32,
        dest_height: i32,
    ) -> bool {
        self.stretch_dibits_with_flags_and_blend(
            bitmap,
            left,
            top,
            dest_width,
            dest_height,
            &ResampleOptions::new(),
            BlendMode::Normal,
        )
    }

    /// `StretchDIBitsWithFlagsAndBlend`
    #[allow(clippy::too_many_arguments)]
    pub fn stretch_dibits_with_flags_and_blend(
        &mut self,
        bitmap: &dyn DIBBase,
        left: i32,
        top: i32,
        dest_width: i32,
        dest_height: i32,
        options: &ResampleOptions,
        blend_mode: BlendMode,
    ) -> bool {
        let dest_rect = Rect::new(
            left,
            top,
            left.wrapping_add(dest_width),
            top.wrapping_add(dest_height),
        );
        let mut clip_box = self.clip_box;
        clip_box.intersect(&dest_rect);
        clip_box.is_empty()
            || self.device_driver.stretch_dibits(
                bitmap,
                0,
                left,
                top,
                dest_width,
                dest_height,
                Some(&clip_box),
                options,
                blend_mode,
            )
    }

    /// `SetBitMask`
    pub fn set_bit_mask(&mut self, bitmap: &dyn DIBBase, left: i32, top: i32, argb: u32) -> bool {
        let src_rect = Rect::new(0, 0, bitmap.width(), bitmap.height());
        self.device_driver
            .set_dibits(bitmap, argb, &src_rect, left, top, BlendMode::Normal)
    }

    /// `StretchBitMask`
    pub fn stretch_bit_mask(
        &mut self,
        bitmap: &dyn DIBBase,
        left: i32,
        top: i32,
        dest_width: i32,
        dest_height: i32,
        color: u32,
    ) -> bool {
        self.stretch_bit_mask_with_flags(
            bitmap,
            left,
            top,
            dest_width,
            dest_height,
            color,
            &ResampleOptions::new(),
        )
    }

    /// `StretchBitMaskWithFlags`
    #[allow(clippy::too_many_arguments)]
    pub fn stretch_bit_mask_with_flags(
        &mut self,
        bitmap: &dyn DIBBase,
        left: i32,
        top: i32,
        dest_width: i32,
        dest_height: i32,
        argb: u32,
        options: &ResampleOptions,
    ) -> bool {
        let dest_rect = Rect::new(
            left,
            top,
            left.wrapping_add(dest_width),
            top.wrapping_add(dest_height),
        );
        let mut clip_box = self.clip_box;
        clip_box.intersect(&dest_rect);
        self.device_driver.stretch_dibits(
            bitmap,
            argb,
            left,
            top,
            dest_width,
            dest_height,
            Some(&clip_box),
            options,
            BlendMode::Normal,
        )
    }

    /// `StartDIBits`
    pub fn start_dibits(
        &mut self,
        bitmap: DibSource,
        alpha: f32,
        argb: u32,
        matrix: &Matrix,
        options: &ResampleOptions,
    ) -> StartResult {
        self.start_dibits_with_blend(bitmap, alpha, argb, matrix, options, BlendMode::Normal)
    }

    /// `StartDIBitsWithBlend`
    pub fn start_dibits_with_blend(
        &mut self,
        bitmap: DibSource,
        alpha: f32,
        argb: u32,
        matrix: &Matrix,
        options: &ResampleOptions,
        blend_mode: BlendMode,
    ) -> StartResult {
        self.device_driver
            .start_dibits(bitmap, alpha, argb, matrix, options, blend_mode)
    }

    /// `ContinueDIBits`
    pub fn continue_dibits(
        &mut self,
        continuation: &mut dyn Continuation,
        pause: Option<&mut dyn PauseIndicator>,
    ) -> bool {
        self.device_driver.continue_dibits(continuation, pause)
    }

    // `DrawNormalText` and `DrawTextPath` are in the module `text_render`.

    /// `DrawFillRect(pUser2Device, rect, FX_COLORREF)`
    pub fn draw_fill_rect(
        &mut self,
        user2device: Option<&Matrix>,
        rect: &FloatRect,
        color: ColorRef,
    ) {
        let mut path = Path::new();
        path.append_float_rect(rect);
        self.draw_path(
            &path,
            user2device,
            None,
            color,
            0,
            &FillRenderOptions::winding_options(),
        );
    }

    /// `DrawFillArea`. Nothing is drawn without points.
    pub fn draw_fill_area(&mut self, user2device: &Matrix, points: &[PointF], color: ColorRef) {
        let Some((first, rest)) = points.split_first() else {
            return;
        };
        let mut path = Path::new();
        path.append_point(*first, PathPointType::Move);
        for point in rest {
            path.append_point(*point, PathPointType::Line);
        }

        self.draw_path(
            &path,
            Some(user2device),
            None,
            color,
            0,
            &FillRenderOptions::even_odd_options(),
        );
    }

    /// `DrawStrokeRect`
    pub fn draw_stroke_rect(
        &mut self,
        user2device: &Matrix,
        rect: &FloatRect,
        color: ColorRef,
        width: f32,
    ) {
        let mut gsd = GraphStateData::default();
        gsd.set_line_width(width);

        let mut path = Path::new();
        path.append_float_rect(rect);
        self.draw_path(
            &path,
            Some(user2device),
            Some(&gsd),
            0,
            color,
            &FillRenderOptions::even_odd_options(),
        );
    }

    /// `DrawStrokeLine`
    pub fn draw_stroke_line(
        &mut self,
        user2device: Option<&Matrix>,
        pt_move_to: PointF,
        pt_line_to: PointF,
        color: ColorRef,
        width: f32,
    ) {
        let mut path = Path::new();
        path.append_point(pt_move_to, PathPointType::Move);
        path.append_point(pt_line_to, PathPointType::Line);

        let mut gsd = GraphStateData::default();
        gsd.set_line_width(width);
        self.draw_path(
            &path,
            user2device,
            Some(&gsd),
            0,
            color,
            &FillRenderOptions::even_odd_options(),
        );
    }

    /// `DrawFillRect(pUser2Device, rect, CFX_Color, nTransparency)`
    pub fn draw_fill_rect_with_color(
        &mut self,
        user2device: Option<&Matrix>,
        rect: &FloatRect,
        color: &Color,
        transparency: i32,
    ) {
        self.draw_fill_rect(user2device, rect, color.to_fx_color(transparency));
    }

    /// `DrawShadow`: horizontal lines one unit apart, going from
    /// `start_gray` at the bottom of `rect` to `end_gray` at its top.
    pub fn draw_shadow(
        &mut self,
        user2device: &Matrix,
        rect: &FloatRect,
        transparency: i32,
        start_gray: i32,
        end_gray: i32,
    ) {
        const BORDER: f32 = 0.5;
        const SEGMENT_WIDTH: f32 = 1.0;
        const LINE_WIDTH: f32 = 1.5;

        let step_gray = end_gray.wrapping_sub(start_gray) as f32 / rect.height();
        let mut start = PointF::new(rect.left, 0.0);
        let mut end = PointF::new(rect.right, 0.0);

        let mut fy = rect.bottom + BORDER;
        while fy <= rect.top - BORDER {
            start.y = fy;
            end.y = fy;
            let gray = start_gray.wrapping_add((step_gray * (fy - rect.bottom)) as i32);
            let color = argb_encode(transparency as u32, gray as u32, gray as u32, gray as u32);
            self.draw_stroke_line(Some(user2device), start, end, color, LINE_WIDTH);

            let next = fy + SEGMENT_WIDTH;
            // Where the floats are too coarse for a step of one, the
            // original never ends; that is where this stops.
            if next == fy {
                break;
            }
            fy = next;
        }
    }

    /// `DrawBorder`
    #[allow(clippy::too_many_arguments)]
    pub fn draw_border(
        &mut self,
        user2device: Option<&Matrix>,
        rect: &FloatRect,
        width: f32,
        color: &Color,
        left_top: &Color,
        right_bottom: &Color,
        style: BorderStyle,
        transparency: i32,
    ) {
        if width <= 0.0 {
            return;
        }

        let left = rect.left;
        let right = rect.right;
        let top = rect.top;
        let bottom = rect.bottom;
        let half_width = width / 2.0;

        match style {
            BorderStyle::Solid => {
                let mut path = Path::new();
                path.append_rect(left, bottom, right, top);
                path.append_rect(left + width, bottom + width, right - width, top - width);
                self.draw_path(
                    &path,
                    user2device,
                    None,
                    color.to_fx_color(transparency),
                    0,
                    &FillRenderOptions::even_odd_options(),
                );
            }
            BorderStyle::Dash => {
                let mut gsd = GraphStateData::default();
                gsd.set_dash_array(vec![3.0, 3.0]);
                gsd.set_line_width(width);

                let mut path = Path::new();
                path.append_point(
                    PointF::new(left + half_width, bottom + half_width),
                    PathPointType::Move,
                );
                path.append_point(
                    PointF::new(left + half_width, top - half_width),
                    PathPointType::Line,
                );
                path.append_point(
                    PointF::new(right - half_width, top - half_width),
                    PathPointType::Line,
                );
                path.append_point(
                    PointF::new(right - half_width, bottom + half_width),
                    PathPointType::Line,
                );
                path.append_point(
                    PointF::new(left + half_width, bottom + half_width),
                    PathPointType::Line,
                );
                self.draw_path(
                    &path,
                    user2device,
                    Some(&gsd),
                    0,
                    color.to_fx_color(transparency),
                    &FillRenderOptions::winding_options(),
                );
            }
            BorderStyle::Beveled | BorderStyle::Inset => {
                let mut gsd = GraphStateData::default();
                gsd.set_line_width(half_width);

                let mut path_left_top = Path::new();
                path_left_top.append_point(
                    PointF::new(left + half_width, bottom + half_width),
                    PathPointType::Move,
                );
                path_left_top.append_point(
                    PointF::new(left + half_width, top - half_width),
                    PathPointType::Line,
                );
                path_left_top.append_point(
                    PointF::new(right - half_width, top - half_width),
                    PathPointType::Line,
                );
                path_left_top
                    .append_point(PointF::new(right - width, top - width), PathPointType::Line);
                path_left_top
                    .append_point(PointF::new(left + width, top - width), PathPointType::Line);
                path_left_top.append_point(
                    PointF::new(left + width, bottom + width),
                    PathPointType::Line,
                );
                path_left_top.append_point(
                    PointF::new(left + half_width, bottom + half_width),
                    PathPointType::Line,
                );
                self.draw_path(
                    &path_left_top,
                    user2device,
                    Some(&gsd),
                    left_top.to_fx_color(transparency),
                    0,
                    &FillRenderOptions::even_odd_options(),
                );

                let mut path_right_bottom = Path::new();
                path_right_bottom.append_point(
                    PointF::new(right - half_width, top - half_width),
                    PathPointType::Move,
                );
                path_right_bottom.append_point(
                    PointF::new(right - half_width, bottom + half_width),
                    PathPointType::Line,
                );
                path_right_bottom.append_point(
                    PointF::new(left + half_width, bottom + half_width),
                    PathPointType::Line,
                );
                path_right_bottom.append_point(
                    PointF::new(left + width, bottom + width),
                    PathPointType::Line,
                );
                path_right_bottom.append_point(
                    PointF::new(right - width, bottom + width),
                    PathPointType::Line,
                );
                path_right_bottom
                    .append_point(PointF::new(right - width, top - width), PathPointType::Line);
                path_right_bottom.append_point(
                    PointF::new(right - half_width, top - half_width),
                    PathPointType::Line,
                );
                self.draw_path(
                    &path_right_bottom,
                    user2device,
                    Some(&gsd),
                    right_bottom.to_fx_color(transparency),
                    0,
                    &FillRenderOptions::even_odd_options(),
                );

                let mut path = Path::new();
                path.append_rect(left, bottom, right, top);
                path.append_rect(
                    left + half_width,
                    bottom + half_width,
                    right - half_width,
                    top - half_width,
                );
                self.draw_path(
                    &path,
                    user2device,
                    Some(&gsd),
                    color.to_fx_color(transparency),
                    0,
                    &FillRenderOptions::even_odd_options(),
                );
            }
            BorderStyle::Underline => {
                let mut gsd = GraphStateData::default();
                gsd.set_line_width(width);

                let mut path = Path::new();
                path.append_point(PointF::new(left, bottom + half_width), PathPointType::Move);
                path.append_point(PointF::new(right, bottom + half_width), PathPointType::Line);
                self.draw_path(
                    &path,
                    user2device,
                    Some(&gsd),
                    0,
                    color.to_fx_color(transparency),
                    &FillRenderOptions::even_odd_options(),
                );
            }
        }
    }

    /// `MultiplyAlpha`
    pub fn multiply_alpha(&mut self, alpha: f32) -> bool {
        self.device_driver.multiply_alpha(alpha)
    }

    /// `MultiplyAlphaMask`
    pub fn multiply_alpha_mask(&mut self, mask: &DIBitmap) -> bool {
        self.device_driver.multiply_alpha_mask(mask)
    }

    /// `SetGroupKnockout`
    pub fn set_group_knockout(&mut self, group_knockout: bool) {
        self.group_knockout = group_knockout;
    }
}

#[cfg(test)]
#[path = "render_device_tests.rs"]
mod tests;
