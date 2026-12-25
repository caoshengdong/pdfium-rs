// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/agg/cfx_agg_imagerenderer.cpp, cfx_agg_imagerenderer.h

//! `CFX_AggImageRenderer`: draws an image, taken through a matrix, into the
//! bitmap of the AGG device. It is what `StartDIBits` of the device returns
//! and `ContinueDIBits` goes on with.

use std::any::Any;

use fxcrt::system::fxsys_roundf;
use fxcrt::{Matrix, Rect};

use super::bitmap_composer::AggBitmapComposer;
use super::clip_rgn::AggClipRgn;
use crate::device::Continuation;
use crate::dib::{
    BitmapRef, BlendMode, DibSource, ImageStretcher, ImageTransformer, ResampleOptions,
    fxargb_mul_alpha,
};
use crate::pause::PauseIndicator;

/// `CFX_AggImageRenderer::State`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Initial,
    Stretching,
    Transforming,
}

/// `CFX_AggImageRenderer`
///
/// The original has a pointer to the clip region of the device, which it
/// expects to stay as it is until the image is drawn. This cannot keep a
/// pointer into the device, so it has a copy of the region as it is when
/// the image is started, which costs little: a rectangle and a mask that is
/// shared.
pub struct AggImageRenderer {
    device: BitmapRef,
    clip_rgn: Option<AggClipRgn>,
    matrix: Matrix,
    transformer: Option<ImageTransformer<DibSource>>,
    stretcher: Option<ImageStretcher<DibSource>>,
    composer: AggBitmapComposer,
    clip_box: Rect,
    alpha: f32,
    mask_color: u32,
    state: State,
    rgb_byte_order: bool,
}

impl AggImageRenderer {
    /// `CFX_AggImageRenderer::CFX_AggImageRenderer`: `matrix` takes the unit
    /// square, which the image fills with its bottom row at y = 0, to the
    /// device. An image that is only scaled and mirrored is stretched, one
    /// that is turned by a quarter as well is stretched into columns, and
    /// any other is transformed.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        device: &BitmapRef,
        clip_rgn: Option<&AggClipRgn>,
        source: DibSource,
        alpha: f32,
        mask_color: u32,
        matrix: &Matrix,
        options: &ResampleOptions,
        rgb_byte_order: bool,
    ) -> Self {
        let mut this = Self {
            device: BitmapRef::clone(device),
            clip_rgn: clip_rgn.cloned(),
            matrix: *matrix,
            transformer: None,
            stretcher: None,
            composer: AggBitmapComposer::new(),
            clip_box: Rect::default(),
            alpha,
            mask_color,
            state: State::Initial,
            rgb_byte_order,
        };
        let matrix = this.matrix;
        let image_rect = matrix.get_unit_rect().get_outer_rect();
        this.clip_box = match clip_rgn {
            Some(clip_rgn) => *clip_rgn.get_box(),
            // A device that somebody is writing at this moment is not drawn
            // on.
            None => match device.try_borrow() {
                Ok(device) => Rect::new(0, 0, device.width(), device.height()),
                Err(_) => Rect::default(),
            },
        };
        this.clip_box.intersect(&image_rect);
        if this.clip_box.is_empty() {
            return this;
        }

        if (matrix.b.abs() >= 0.5 || matrix.a == 0.0) || (matrix.c.abs() >= 0.5 || matrix.d == 0.0)
        {
            if matrix.a.abs() < matrix.b.abs() / 20.0
                && matrix.d.abs() < matrix.c.abs() / 20.0
                && matrix.a.abs() < 0.5
                && matrix.d.abs() < 0.5
            {
                let dest_width = image_rect.width();
                let dest_height = image_rect.height();
                let mut bitmap_clip = this.clip_box;
                bitmap_clip.offset(
                    image_rect.left.wrapping_neg(),
                    image_rect.top.wrapping_neg(),
                );
                bitmap_clip = bitmap_clip.swapped_clip_box(
                    dest_width,
                    dest_height,
                    matrix.c > 0.0,
                    matrix.b < 0.0,
                );
                let flip_x = matrix.c > 0.0;
                let flip_y = matrix.b < 0.0;
                this.composer.compose(
                    device,
                    clip_rgn,
                    alpha,
                    mask_color,
                    &this.clip_box,
                    true,
                    flip_x,
                    flip_y,
                    rgb_byte_order,
                    BlendMode::Normal,
                );
                let mut stretcher =
                    ImageStretcher::new(source, dest_height, dest_width, bitmap_clip, *options);
                if stretcher.start(&mut this.composer) {
                    this.state = State::Stretching;
                }
                this.stretcher = Some(stretcher);
                return this;
            }
            this.state = State::Transforming;
            this.transformer = Some(ImageTransformer::new(
                source,
                &matrix,
                *options,
                Some(&this.clip_box),
            ));
            return this;
        }

        let mut dest_width = image_rect.width();
        if matrix.a < 0.0 {
            dest_width = dest_width.wrapping_neg();
        }

        let mut dest_height = image_rect.height();
        if matrix.d > 0.0 {
            dest_height = dest_height.wrapping_neg();
        }

        if dest_width == 0 || dest_height == 0 {
            return this;
        }

        let mut bitmap_clip = this.clip_box;
        bitmap_clip.offset(
            image_rect.left.wrapping_neg(),
            image_rect.top.wrapping_neg(),
        );
        this.composer.compose(
            device,
            clip_rgn,
            alpha,
            mask_color,
            &this.clip_box,
            false,
            false,
            false,
            rgb_byte_order,
            BlendMode::Normal,
        );
        this.state = State::Stretching;
        let mut stretcher =
            ImageStretcher::new(source, dest_width, dest_height, bitmap_clip, *options);
        stretcher.start(&mut this.composer);
        this.stretcher = Some(stretcher);
        this
    }

    /// `Continue`: goes on with the image. Returns true if `pause` stopped
    /// the work, which is then to be continued, and false when the image is
    /// drawn or cannot be.
    pub fn continue_(&mut self, pause: Option<&mut dyn PauseIndicator>) -> bool {
        if self.state == State::Stretching {
            return match self.stretcher.as_mut() {
                Some(stretcher) => stretcher.continue_(&mut self.composer, pause),
                None => false,
            };
        }
        if self.state != State::Transforming {
            return false;
        }
        let Some(transformer) = self.transformer.as_mut() else {
            return false;
        };
        if transformer.continue_(pause) {
            return true;
        }

        let Some(mut bitmap) = transformer.detach_bitmap() else {
            return false;
        };
        if bitmap.buffer().is_empty() {
            return false;
        }

        let (clip_rect, clip_mask) = match &self.clip_rgn {
            Some(clip_rgn) => (
                Some(clip_rgn.get_box()),
                clip_rgn.get_mask().map(|mask| &**mask),
            ),
            None => (None, None),
        };
        let result = *transformer.result();
        let Ok(mut device) = self.device.try_borrow_mut() else {
            return false;
        };
        if bitmap.is_mask_format() {
            if self.alpha != 1.0 {
                self.mask_color =
                    fxargb_mul_alpha(self.mask_color, fxsys_roundf(self.alpha * 255.0) as u32);
            }
            device.composite_mask(
                result.left,
                result.top,
                bitmap.width(),
                bitmap.height(),
                &bitmap,
                self.mask_color,
                0,
                0,
                BlendMode::Normal,
                clip_rect,
                clip_mask,
                self.rgb_byte_order,
            );
        } else {
            bitmap.multiply_alpha(self.alpha);
            device.composite_bitmap(
                result.left,
                result.top,
                bitmap.width(),
                bitmap.height(),
                &bitmap,
                0,
                0,
                BlendMode::Normal,
                clip_rect,
                clip_mask,
                self.rgb_byte_order,
            );
        }
        false
    }
}

impl Continuation for AggImageRenderer {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::dib::{DIBitmap, DibFormat};

    fn device(width: i32, height: i32, format: DibFormat) -> BitmapRef {
        Rc::new(RefCell::new(
            DIBitmap::with_size(width, height, format).unwrap(),
        ))
    }

    /// A kBgr image of 2 by 2 pixels: 1 2 / 3 4, the three bytes of a pixel
    /// being the same.
    fn source() -> DibSource {
        let mut source = DIBitmap::with_size(2, 2, DibFormat::Bgr).unwrap();
        source.writable_scanline(0)[..6].copy_from_slice(&[1, 1, 1, 2, 2, 2]);
        source.writable_scanline(1)[..6].copy_from_slice(&[3, 3, 3, 4, 4, 4]);
        Rc::new(source)
    }

    /// Draws the image through `matrix` into a kBgr device of 2 by 2 pixels
    /// and returns the first byte of each pixel.
    fn draw(matrix: &Matrix) -> (State, Vec<u8>) {
        let bitmap = device(2, 2, DibFormat::Bgr);
        let mut renderer = AggImageRenderer::new(
            &bitmap,
            None,
            source(),
            1.0,
            0,
            matrix,
            &ResampleOptions::new(),
            false,
        );
        let state = renderer.state;
        assert!(!renderer.continue_(None));
        let bitmap = bitmap.borrow();
        let pixels = vec![
            bitmap.scanline(0)[0],
            bitmap.scanline(0)[3],
            bitmap.scanline(1)[0],
            bitmap.scanline(1)[3],
        ];
        (state, pixels)
    }

    #[test]
    fn scaled_and_mirrored_images_are_stretched() {
        // Upright.
        assert_eq!(
            draw(&Matrix::new(2.0, 0.0, 0.0, -2.0, 0.0, 2.0)),
            (State::Stretching, vec![1, 2, 3, 4])
        );
        // Upside down.
        assert_eq!(
            draw(&Matrix::new(2.0, 0.0, 0.0, 2.0, 0.0, 0.0)),
            (State::Stretching, vec![3, 4, 1, 2])
        );
        // Mirrored.
        assert_eq!(
            draw(&Matrix::new(-2.0, 0.0, 0.0, -2.0, 2.0, 2.0)),
            (State::Stretching, vec![2, 1, 4, 3])
        );
    }

    #[test]
    fn images_turned_by_a_quarter_are_stretched_into_columns() {
        let (state, pixels) = draw(&Matrix::new(0.0, 2.0, 2.0, 0.0, 0.0, 0.0));
        // The stretcher is done at once for a small image.
        assert_eq!(state, State::Initial);
        assert_eq!(pixels, [3, 1, 4, 2]);
        let (_, pixels) = draw(&Matrix::new(0.0, -2.0, -2.0, 0.0, 2.0, 2.0));
        assert_eq!(pixels, [2, 4, 1, 3]);
    }

    #[test]
    fn other_images_are_transformed() {
        let bitmap = device(4, 4, DibFormat::Bgr);
        let renderer = AggImageRenderer::new(
            &bitmap,
            None,
            source(),
            1.0,
            0,
            &Matrix::new(2.0, 1.0, -1.0, 2.0, 1.0, 0.0),
            &ResampleOptions::new(),
            false,
        );
        assert_eq!(renderer.state, State::Transforming);
        assert!(renderer.transformer.is_some());
        assert!(renderer.stretcher.is_none());
    }

    #[test]
    fn images_outside_the_clip_are_not_started() {
        let bitmap = device(2, 2, DibFormat::Bgr);
        let mut renderer = AggImageRenderer::new(
            &bitmap,
            None,
            source(),
            1.0,
            0,
            &Matrix::new(2.0, 0.0, 0.0, -2.0, 5.0, 9.0),
            &ResampleOptions::new(),
            false,
        );
        assert_eq!(renderer.state, State::Initial);
        assert!(renderer.stretcher.is_none());
        assert!(!renderer.continue_(None));
        assert!(bitmap.borrow().buffer().iter().all(|&byte| byte == 0));

        // The clip of the device counts, as it is when the image starts.
        let mut clip_rgn = AggClipRgn::new(2, 2);
        clip_rgn.intersect_rect(&Rect::new(1, 0, 2, 1));
        let mut renderer = AggImageRenderer::new(
            &bitmap,
            Some(&clip_rgn),
            source(),
            1.0,
            0,
            &Matrix::new(2.0, 0.0, 0.0, -2.0, 0.0, 2.0),
            &ResampleOptions::new(),
            false,
        );
        assert!(!renderer.continue_(None));
        let bitmap = bitmap.borrow();
        assert_eq!(&bitmap.scanline(0)[..6], [0, 0, 0, 2, 2, 2]);
        assert_eq!(&bitmap.scanline(1)[..6], [0; 6]);
    }
}
