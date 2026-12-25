// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/render/cpdf_devicebuffer.cpp, cpdf_devicebuffer.h

//! `CPDF_DeviceBuffer`: a bitmap that something is drawn into before it goes
//! to the device.
//!
//! Left out is what is there for Windows printers: a lower resolution, and
//! drawing the background into the bitmap for a device that cannot be read.

use std::rc::Rc;

use fxcrt::{FloatRect, Matrix, Rect};
use fxge::device::RenderDevice;
use fxge::dib::{BitmapRef, DibFormat};

use crate::util::new_bitmap;

/// `CPDF_DeviceBuffer`
#[derive(Debug)]
pub struct DeviceBuffer {
    bitmap: BitmapRef,
    rect: Rect,
    matrix: Matrix,
}

impl DeviceBuffer {
    /// `CPDF_DeviceBuffer::CalculateMatrix`: from the device to a bitmap of
    /// the part `rect` of it.
    pub fn calculate_matrix(rect: &Rect) -> Matrix {
        let mut matrix = Matrix::IDENTITY;
        matrix.translate(
            rect.left.wrapping_neg() as f32,
            rect.top.wrapping_neg() as f32,
        );
        matrix
    }

    /// `CPDF_DeviceBuffer(...)` with `Initialize`: a buffer for the part
    /// `rect` of a device, transparent. `None` if there is no such bitmap.
    pub fn new(rect: &Rect) -> Option<Self> {
        let matrix = Self::calculate_matrix(rect);
        let bitmap_rect = matrix
            .transform_rect(&FloatRect::from_rect(rect))
            .get_outer_rect();
        Some(DeviceBuffer {
            bitmap: new_bitmap(bitmap_rect.width(), bitmap_rect.height(), DibFormat::Bgra)?,
            rect: *rect,
            matrix,
        })
    }

    /// The bitmap, which PDFium's `Initialize` returns.
    pub fn bitmap(&self) -> &BitmapRef {
        &self.bitmap
    }

    /// `CPDF_DeviceBuffer::GetMatrix`
    pub fn get_matrix(&self) -> &Matrix {
        &self.matrix
    }

    /// `CPDF_DeviceBuffer::OutputToDevice`
    pub fn output_to_device(&self, device: &mut RenderDevice) {
        let bitmap = Rc::clone(&self.bitmap);
        device.set_dibits(&*bitmap, self.rect.left, self.rect.top);
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;

    #[test]
    fn to_the_device_and_back() {
        let target = new_bitmap(4, 4, DibFormat::Bgrx).unwrap();
        target.borrow_mut().clear(0xffff_ffff);
        let mut device = RenderDevice::create_for_bitmap(Rc::clone(&target), None, false).unwrap();
        let buffer = DeviceBuffer::new(&Rect::new(1, 2, 3, 3)).unwrap();
        assert_eq!(buffer.bitmap().borrow().width(), 2);
        assert_eq!(buffer.bitmap().borrow().height(), 1);
        assert_eq!(
            *buffer.get_matrix(),
            Matrix::new(1.0, 0.0, 0.0, 1.0, -1.0, -2.0)
        );
        buffer.bitmap().borrow_mut().clear(0xff00_00ff);
        buffer.output_to_device(&mut device);
        let target = target.borrow();
        assert_eq!(&target.scanline(2)[..3], [255, 255, 255]);
        assert_eq!(&target.scanline(2)[4..7], [255, 0, 0]);
        assert_eq!(&target.scanline(2)[8..11], [255, 0, 0]);
        assert_eq!(&target.scanline(2)[12..15], [255, 255, 255]);
        assert_eq!(&target.scanline(1)[4..7], [255, 255, 255]);
        assert!(DeviceBuffer::new(&Rect::new(0, 0, 0, 3)).is_none());
    }
}
