// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/agg/cfx_agg_cliprgn.cpp, cfx_agg_cliprgn.h

//! `CFX_AggClipRgn`: the clip of the AGG device, a box and, where the clip
//! is not a rectangle, the coverage of every pixel of the box.
//!
//! A mask is never changed once it is part of a clip region: copies of the
//! region (the saved states of the device) share it.

use std::rc::Rc;

use fxcrt::Rect;

use crate::dib::{DIBitmap, DibFormat};

/// How far `value` is from `origin`, which is not after it, as an offset
/// into a scanline. A distance that an `int` does not hold (the original
/// overflows) is past the end of every scanline.
fn distance(value: i32, origin: i32) -> usize {
    usize::try_from(i64::from(value) - i64::from(origin)).unwrap_or(usize::MAX)
}

/// `CFX_AggClipRgn`
#[derive(Clone, Debug)]
pub struct AggClipRgn {
    box_: Rect,
    mask: Option<Rc<DIBitmap>>,
}

impl AggClipRgn {
    /// `CFX_AggClipRgn::CFX_AggClipRgn`
    pub fn new(device_width: i32, device_height: i32) -> Self {
        Self {
            box_: Rect::new(0, 0, device_width, device_height),
            mask: None,
        }
    }

    /// `GetBox`
    pub fn get_box(&self) -> &Rect {
        &self.box_
    }

    /// `GetMask`
    pub fn get_mask(&self) -> Option<&Rc<DIBitmap>> {
        self.mask.as_ref()
    }

    /// `IntersectRect`
    pub fn intersect_rect(&mut self, rect: &Rect) {
        match self.mask.take() {
            None => self.box_.intersect(rect),
            Some(mask) => {
                let box_ = self.box_;
                self.intersect_mask_and_rect(*rect, box_, mask);
            }
        }
    }

    /// `IntersectMask`: `mask` is a k8bppMask bitmap whose left top corner
    /// is at (`left`, `top`) of the device.
    pub fn intersect_mask(&mut self, left: i32, top: i32, mask: Rc<DIBitmap>) {
        let mask_box = Rect::new(
            left,
            top,
            left.wrapping_add(mask.width()),
            top.wrapping_add(mask.height()),
        );
        if !mask_box.is_empty() && mask.format() != DibFormat::Mask8bpp {
            // A CHECK in the original: non-empty masks have the right
            // format. Such a mask clips nothing here.
            return;
        }

        let Some(old_mask) = self.mask.take() else {
            let box_ = self.box_;
            self.intersect_mask_and_rect(box_, mask_box, mask);
            return;
        };

        let mut new_box = self.box_;
        new_box.intersect(&mask_box);
        if new_box.is_empty() {
            self.mask = None;
            self.box_ = new_box;
            return;
        }

        let width = new_box.width();
        let mut new_dib = DIBitmap::new();
        if !new_dib.create(width, new_box.height(), DibFormat::Mask8bpp) {
            // A CHECK in the original.
            self.mask = None;
            self.box_ = Rect::default();
            return;
        }
        let width_size = width as usize;
        let old_offset = distance(new_box.left, self.box_.left);
        let mask_offset = distance(new_box.left, left);
        for row in new_box.top..new_box.bottom {
            let old_scan = old_mask.scanline(row.wrapping_sub(self.box_.top));
            let old_scan = old_offset
                .checked_add(width_size)
                .and_then(|end| old_scan.get(old_offset..end))
                .unwrap_or(&[]);
            let mask_scan = mask.scanline(row.wrapping_sub(top));
            let mask_scan = mask_scan.get(mask_offset..).unwrap_or(&[]);
            let new_scan = new_dib.writable_scanline(row - new_box.top);
            for ((old_val, mask_val), new_val) in old_scan.iter().zip(mask_scan).zip(new_scan) {
                *new_val = (u32::from(*old_val) * u32::from(*mask_val) / 255) as u8;
            }
        }
        self.box_ = new_box;
        self.mask = Some(Rc::new(new_dib));
    }

    /// `IntersectMaskAndRect`
    fn intersect_mask_and_rect(&mut self, rect: Rect, mask_rect: Rect, old_mask: Rc<DIBitmap>) {
        self.box_ = rect;
        self.box_.intersect(&mask_rect);
        if self.box_.is_empty() {
            self.mask = None;
            return;
        }
        if self.box_ == mask_rect {
            self.mask = Some(old_mask);
            return;
        }
        let mut mask = DIBitmap::new();
        if !mask.create(self.box_.width(), self.box_.height(), DibFormat::Mask8bpp) {
            // A CHECK in the original.
            self.mask = None;
            self.box_ = Rect::default();
            return;
        }
        let offset = distance(self.box_.left, mask_rect.left);
        let width = self.box_.width() as usize;
        for row in self.box_.top..self.box_.bottom {
            let src_scan = old_mask.scanline(row.wrapping_sub(mask_rect.top));
            let Some(src_scan) = offset
                .checked_add(width)
                .and_then(|end| src_scan.get(offset..end))
            else {
                continue;
            };
            let dest_scan = mask.writable_scanline(row - self.box_.top);
            if let Some(dest_scan) = dest_scan.get_mut(..width) {
                dest_scan.copy_from_slice(src_scan);
            }
        }
        self.mask = Some(Rc::new(mask));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_mask(width: i32, height: i32, fill_val: u8) -> Rc<DIBitmap> {
        let mut bitmap = DIBitmap::new();
        assert!(bitmap.create(width, height, DibFormat::Mask8bpp));
        bitmap.writable_buffer().fill(fill_val);
        Rc::new(bitmap)
    }

    fn create_gradient_mask(width: i32, height: i32) -> Rc<DIBitmap> {
        let mut bitmap = DIBitmap::new();
        assert!(bitmap.create(width, height, DibFormat::Mask8bpp));
        for row in 0..height {
            let scan = bitmap.writable_scanline(row);
            for col in 0..width {
                // Give each pixel a unique value based on its row and column
                // (for masks up to 10x10) so offset bugs are caught, starting
                // at 100 so multiplying two masks and dividing by 255 does
                // not round down to 0.
                scan[col as usize] = (100 + row * 10 + col) as u8;
            }
        }
        Rc::new(bitmap)
    }

    // Intersecting disjoint rects produces an empty clip box, and subsequent
    // IntersectMask() calls on an empty clip leave GetMask() null.
    #[test]
    fn empty_clip() {
        let mut clip = AggClipRgn::new(10, 10);
        assert_eq!(Rect::new(0, 0, 10, 10), *clip.get_box());
        assert!(clip.get_mask().is_none());

        clip.intersect_rect(&Rect::new(20, 20, 30, 30));
        assert!(clip.get_box().is_empty());
        assert!(clip.get_mask().is_none());

        let mask = create_mask(5, 5, 255);
        clip.intersect_mask(0, 0, mask);
        assert!(clip.get_box().is_empty());
        assert!(clip.get_mask().is_none());
    }

    // When no mask exists yet and the incoming mask lies completely within
    // GetBox(), IntersectMask() adopts the bitmap directly without copying.
    #[test]
    fn initial_mask_matching_box() {
        let mut clip = AggClipRgn::new(5, 5);
        let mask = create_mask(5, 5, 128);
        clip.intersect_mask(0, 0, Rc::clone(&mask));

        assert_eq!(Rect::new(0, 0, 5, 5), *clip.get_box());
        let clip_mask = clip.get_mask().expect("mask");
        assert!(Rc::ptr_eq(&mask, clip_mask));
        assert_eq!(128, clip_mask.scanline(0)[0]);
    }

    // When no mask exists yet and the incoming mask extends outside GetBox(),
    // IntersectMask() allocates a new bitmap cropped to the intersection.
    #[test]
    fn initial_mask_sub_box() {
        let mut clip = AggClipRgn::new(4, 4);
        clip.intersect_rect(&Rect::new(1, 2, 4, 4));

        let mask = create_gradient_mask(4, 4);
        clip.intersect_mask(0, 0, Rc::clone(&mask));

        assert_eq!(Rect::new(1, 2, 4, 4), *clip.get_box());
        let clip_mask = clip.get_mask().expect("mask");
        assert!(!Rc::ptr_eq(&mask, clip_mask));
        assert_eq!(3, clip_mask.width());
        assert_eq!(2, clip_mask.height());

        for row in 0..2 {
            let actual_scan = clip_mask.scanline(row);
            let expected_scan = mask.scanline(row + 2);
            for col in 0..3 {
                assert_eq!(expected_scan[col + 1], actual_scan[col]);
            }
        }
    }

    // Intersecting two masks with identical bounds multiplies pixel values as
    // (old_val * new_val) / 255.
    #[test]
    fn matching_box_mask_intersection() {
        let mut clip = AggClipRgn::new(4, 4);
        let mask1 = create_mask(4, 4, 200);
        clip.intersect_mask(0, 0, mask1);

        assert_eq!(200, clip.get_mask().expect("mask").scanline(0)[0]);

        let mask2 = create_mask(4, 4, 100);
        clip.intersect_mask(0, 0, mask2);

        // 200 * 100 / 255 = 78.
        let clip_mask = clip.get_mask().expect("mask");
        for row in 0..4 {
            let scan = clip_mask.scanline(row);
            for value in &scan[..4] {
                assert_eq!(78, *value);
            }
        }
    }

    // Copying a CFX_AggClipRgn shares the underlying mask bitmap, so a
    // subsequent IntersectMask() call allocates a new bitmap without mutating
    // the copy.
    #[test]
    fn saved_clip_preserved() {
        let mut clip = AggClipRgn::new(4, 4);
        let mask1 = create_mask(4, 4, 255);
        clip.intersect_mask(0, 0, mask1);

        // Copy clip (simulating SaveState).
        let saved_clip = clip.clone();

        let mask2 = create_mask(4, 4, 128);
        clip.intersect_mask(0, 0, mask2);

        // The saved clip must not be modified.
        let saved_mask = saved_clip.get_mask().expect("mask");
        assert_eq!(255, saved_mask.scanline(0)[0]);

        // The modified clip must have the multiplied result.
        let clip_mask = clip.get_mask().expect("mask");
        assert_eq!(128, clip_mask.scanline(0)[0]);
        assert!(!Rc::ptr_eq(saved_mask, clip_mask));
    }

    // Intersecting partially overlapping gradient masks exercises non-zero row
    // and column offsets into both the existing mask and the incoming mask.
    #[test]
    fn shrinking_mask_intersection() {
        let mut clip = AggClipRgn::new(4, 4);
        let mask1 = create_gradient_mask(3, 3);
        clip.intersect_mask(0, 1, Rc::clone(&mask1));

        // Overlaps (0, 1, 3, 4) with (1, 0, 4, 3) -> (1, 1, 3, 3).
        let mask2 = create_gradient_mask(3, 3);
        clip.intersect_mask(1, 0, Rc::clone(&mask2));

        assert_eq!(Rect::new(1, 1, 3, 3), *clip.get_box());
        let clip_mask = clip.get_mask().expect("mask");
        assert_eq!(2, clip_mask.width());
        assert_eq!(2, clip_mask.height());

        // The intersection starts at (1, 1), which is offset by col=1 in
        // `mask1` at (0, 1) and by row=1 in `mask2` at (1, 0).
        for row in 0..2 {
            let scan = clip_mask.scanline(row);
            let scan1 = mask1.scanline(row);
            let scan2 = mask2.scanline(row + 1);
            for col in 0..2 {
                let expected = (u32::from(scan1[col + 1]) * u32::from(scan2[col]) / 255) as u8;
                assert_eq!(expected, scan[col]);
            }
        }
    }
}
