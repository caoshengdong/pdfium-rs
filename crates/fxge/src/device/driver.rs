// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/renderdevicedriver_iface.cpp,
// renderdevicedriver_iface.h

//! `RenderDeviceDriverIface`: what a render device draws with.
//!
//! Left out: what only the Windows build has (the printer device type,
//! `kNotSupported`, `GetHorzSize`, `GetVertSize`) and what only the Skia
//! build has (`RenderCapFillStrokePath`, `RenderCapShading`,
//! `RenderCapPremultipliedAlpha`, `DrawShading`, `SetBitsWithMask`,
//! `SyncInternalBitmaps`).

use std::any::Any;

use fxcrt::{Matrix, PointF, Rect};

use crate::dib::{BitmapRef, BlendMode, DIBBase, DIBitmap, DibSource, ResampleOptions};
use crate::fill_render_options::FillRenderOptions;
use crate::font::Font;
use crate::graphstate::GraphStateData;
use crate::path::Path;
use crate::pause::PauseIndicator;
use crate::text_char_pos::TextCharPos;
use crate::text_render_options::TextRenderOptions;

/// `DeviceType`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceType {
    /// `kDisplay`
    Display,
}

/// `RenderDeviceDriverIface::Result`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverResult {
    /// `kFailure`
    Failure,
    /// `kSuccess`
    Success,
}

/// `RenderDeviceDriverIface::Continuation`: context for continuation when
/// not rendering in a single shot. The driver that made it gets it back in
/// `continue_dibits` and finds its own type in it with `as_any_mut`.
pub trait Continuation: Any {
    /// The continuation as `Any`, to be downcast by the driver that made it.
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// `RenderDeviceDriverIface::StartResult`
pub struct StartResult {
    /// `result`
    pub result: DriverResult,
    /// `continuation`
    pub continuation: Option<Box<dyn Continuation>>,
}

impl StartResult {
    /// `StartResult::StartResult`
    pub fn new(result: DriverResult, continuation: Option<Box<dyn Continuation>>) -> Self {
        Self {
            result,
            continuation,
        }
    }
}

/// `RenderDeviceDriverIface`
pub trait RenderDeviceDriver {
    /// `GetDeviceType`
    fn get_device_type(&self) -> DeviceType;

    /// `RenderCapGetBits`
    fn render_cap_get_bits(&self) -> bool {
        false
    }

    /// `RenderCapAlphaImage`
    fn render_cap_alpha_image(&self) -> bool {
        false
    }

    /// `RenderCapBlendMode`
    fn render_cap_blend_mode(&self) -> bool {
        false
    }

    /// `RenderCapSoftClip`
    fn render_cap_soft_clip(&self) -> bool {
        false
    }

    /// `RenderCapAlphaOutput`
    fn render_cap_alpha_output(&self) -> bool {
        false
    }

    /// `RenderCapByteMaskOutput`
    fn render_cap_byte_mask_output(&self) -> bool {
        false
    }

    /// `GetPixelWidth`
    fn get_pixel_width(&self) -> i32;

    /// `GetPixelHeight`
    fn get_pixel_height(&self) -> i32;

    /// `GetBitsPerPixel`
    fn get_bits_per_pixel(&self) -> i32;

    /// `Clear`
    fn clear(&mut self, color: u32);

    /// `SaveState`
    fn save_state(&mut self);

    /// `RestoreState`
    fn restore_state(&mut self, keep_saved: bool);

    /// `SetBaseClip`
    fn set_base_clip(&mut self, _rect: &Rect) {}

    /// `SetClip_PathFill`
    fn set_clip_path_fill(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        fill_options: &FillRenderOptions,
    ) -> bool;

    /// `SetClip_PathStroke`
    fn set_clip_path_stroke(
        &mut self,
        _path: &Path,
        _object2device: Option<&Matrix>,
        _graph_state: Option<&GraphStateData>,
    ) -> bool {
        false
    }

    /// `DrawPath`
    #[allow(clippy::too_many_arguments)]
    fn draw_path(
        &mut self,
        path: &Path,
        object2device: Option<&Matrix>,
        graph_state: Option<&GraphStateData>,
        fill_color: u32,
        stroke_color: u32,
        group_knockout: bool,
        fill_options: &FillRenderOptions,
    ) -> bool;

    /// `FillRect`
    fn fill_rect(&mut self, _rect: &Rect, _fill_color: u32) -> bool {
        false
    }

    /// `DrawCosmeticLine`
    fn draw_cosmetic_line(
        &mut self,
        _pt_move_to: PointF,
        _pt_line_to: PointF,
        _color: u32,
    ) -> bool {
        false
    }

    /// `GetClipBox`
    fn get_clip_box(&self) -> Rect;

    /// `GetDIBits`: copies the pixels of the device at (`left`, `top`) into
    /// `bitmap`.
    fn get_dibits(&self, _bitmap: &mut DIBitmap, _left: i32, _top: i32) -> bool {
        false
    }

    /// `GetBackDrop`
    fn get_back_drop(&self) -> Option<BitmapRef> {
        None
    }

    /// `SetDIBits`
    fn set_dibits(
        &mut self,
        bitmap: &dyn DIBBase,
        color: u32,
        src_rect: &Rect,
        dest_left: i32,
        dest_top: i32,
        blend_type: BlendMode,
    ) -> bool;

    /// `StretchDIBits`
    #[allow(clippy::too_many_arguments)]
    fn stretch_dibits(
        &mut self,
        bitmap: &dyn DIBBase,
        color: u32,
        dest_left: i32,
        dest_top: i32,
        dest_width: i32,
        dest_height: i32,
        clip_rect: Option<&Rect>,
        options: &ResampleOptions,
        blend_type: BlendMode,
    ) -> bool;

    /// `StartDIBits`
    fn start_dibits(
        &mut self,
        bitmap: DibSource,
        alpha: f32,
        color: u32,
        matrix: &Matrix,
        options: &ResampleOptions,
        blend_type: BlendMode,
    ) -> StartResult;

    /// `ContinueDIBits`
    fn continue_dibits(
        &mut self,
        _continuation: &mut dyn Continuation,
        _pause: Option<&mut dyn PauseIndicator>,
    ) -> bool {
        false
    }

    /// `DrawDeviceText`: draws text by the means of the device; false if it
    /// cannot, and the render device draws it.
    fn draw_device_text(
        &mut self,
        _char_pos: &[TextCharPos],
        _font: &Font,
        _object2device: &Matrix,
        _font_size: f32,
        _color: u32,
        _options: &TextRenderOptions,
    ) -> bool {
        false
    }

    /// `GetDriverType`
    fn get_driver_type(&self) -> i32 {
        0
    }

    /// `MultiplyAlpha`: multiplies the device by a constant alpha, returning
    /// true on success. The device must be bitmap-based and not of a mask
    /// format. Its bitmap is kBgra afterwards when `alpha` is not 1.
    fn multiply_alpha(&mut self, alpha: f32) -> bool;

    /// `MultiplyAlphaMask`: multiplies the device by an alpha mask,
    /// returning true on success. The device must be bitmap-based and kBgra
    /// or kBgrx; `mask` must be k8bppMask and of the size of the device. The
    /// bitmap of the device is kBgra afterwards.
    fn multiply_alpha_mask(&mut self, mask: &DIBitmap) -> bool;
}
