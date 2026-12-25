// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/render/cpdf_scaledrenderbuffer.cpp, cpdf_scaledrenderbuffer.h

//! `CPDF_ScaledRenderBuffer`: a part of a page, drawn into a bitmap of a
//! limited size, for a device that cannot be read. PDFium only has this for
//! printing on Windows; here it serves any driver of that kind.

use std::rc::Rc;

use fxcrt::{FloatRect, Matrix, Rect};
use fxge::device::RenderDevice;
use fxge::dib::{DIBitmap, DibFormat};

use crate::devicebuffer::DeviceBuffer;
use crate::rendercontext::{ObjectId, RenderContext};
use crate::renderoptions::RenderOptions;
use crate::util::new_bitmap;

/// `kImageSizeLimitBytes`
const IMAGE_SIZE_LIMIT_BYTES: u32 = 30 * 1024 * 1024;

/// `CPDF_ScaledRenderBuffer`
pub struct ScaledRenderBuffer {
    bitmap_device: RenderDevice,
    rect: Rect,
    matrix: Matrix,
}

impl ScaledRenderBuffer {
    /// `CPDF_ScaledRenderBuffer(CFX_RenderDevice* device, const FX_RECT&
    /// rect)` with `Initialize`: a buffer that has what is behind `object`.
    /// `None` if there is no bitmap that is small enough.
    pub(crate) fn new(
        device: &RenderDevice,
        rect: &Rect,
        context: &RenderContext<'_>,
        object: ObjectId,
        options: &RenderOptions,
    ) -> Option<Self> {
        let mut matrix = DeviceBuffer::calculate_matrix(rect);
        let format = if device.render_cap_alpha_output() {
            DibFormat::Bgra
        } else {
            DibFormat::Bgr
        };
        loop {
            let bitmap_rect = matrix
                .transform_rect(&FloatRect::from_rect(rect))
                .get_outer_rect();
            let (width, height) = (bitmap_rect.width(), bitmap_rect.height());
            let pitch_size = DIBitmap::calculate_pitch_and_size(width, height, format, 0)?;
            if pitch_size.size <= IMAGE_SIZE_LIMIT_BYTES
                && let Some(bitmap) = new_bitmap(width, height, format)
                && let Some(mut bitmap_device) =
                    RenderDevice::create_for_bitmap(bitmap, None, false)
            {
                context.get_background_to_device(
                    &mut bitmap_device,
                    Some(object),
                    Some(options),
                    &matrix,
                );
                return Some(ScaledRenderBuffer {
                    bitmap_device,
                    rect: *rect,
                    matrix,
                });
            }

            // Once dimensions are at a minimum, further scaling cannot help.
            if width <= 1 && height <= 1 {
                return None;
            }
            matrix.scale(0.5, 0.5);
        }
    }

    /// `CPDF_ScaledRenderBuffer::GetDevice`
    pub fn get_device(&mut self) -> &mut RenderDevice {
        &mut self.bitmap_device
    }

    /// `CPDF_ScaledRenderBuffer::GetMatrix`
    pub fn get_matrix(&self) -> &Matrix {
        &self.matrix
    }

    /// `CPDF_ScaledRenderBuffer::OutputToDevice`
    pub fn output_to_device(&self, device: &mut RenderDevice) {
        if let Some(bitmap) = self.bitmap_device.get_bitmap() {
            device.stretch_dibits(
                &*Rc::clone(&bitmap),
                self.rect.left,
                self.rect.top,
                self.rect.width(),
                self.rect.height(),
            );
        }
    }
}
