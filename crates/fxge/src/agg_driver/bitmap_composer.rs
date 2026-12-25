// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/agg/cfx_agg_bitmapcomposer.cpp, cfx_agg_bitmapcomposer.h

//! `CFX_AggBitmapComposer`: composites the scanlines an image stretcher
//! makes into the bitmap of the device, through its clip.

use std::rc::Rc;

use fxcrt::Rect;
use fxcrt::system::fxsys_roundf;

use super::clip_rgn::AggClipRgn;
use crate::dib::{BitmapRef, BlendMode, DIBitmap, DibFormat, ScanlineComposer, ScanlineCompositor};

/// `CFX_AggBitmapComposer`
///
/// The original has a pointer to the clip region of the device. This has a
/// copy of the region as it is when `compose` is called, which costs little
/// (a rectangle and a shared mask) and is the same, as the device does not
/// change its clip while an image is drawn.
#[derive(Debug)]
pub struct AggBitmapComposer {
    bitmap: Option<BitmapRef>,
    clip_rgn: Option<AggClipRgn>,
    src_format: DibFormat,
    dest_left: i32,
    dest_top: i32,
    dest_width: i32,
    dest_height: i32,
    alpha: f32,
    mask_color: u32,
    clip_mask: Option<Rc<DIBitmap>>,
    compositor: ScanlineCompositor,
    vertical: bool,
    flip_x: bool,
    flip_y: bool,
    rgb_byte_order: bool,
    blend_mode: BlendMode,
    scanline_v: Vec<u8>,
    clip_scan_v: Vec<u8>,
    add_clip_scan: Vec<u8>,
    /// Whether `set_info` has made the compositor ready. Not in the
    /// original, in which nothing is composed after a `SetInfo` that
    /// failed.
    ready: bool,
}

impl Default for AggBitmapComposer {
    fn default() -> Self {
        Self::new()
    }
}

impl AggBitmapComposer {
    /// `CFX_AggBitmapComposer::CFX_AggBitmapComposer`
    pub fn new() -> Self {
        Self {
            bitmap: None,
            clip_rgn: None,
            src_format: DibFormat::Invalid,
            dest_left: 0,
            dest_top: 0,
            dest_width: 0,
            dest_height: 0,
            alpha: 0.0,
            mask_color: 0,
            clip_mask: None,
            compositor: ScanlineCompositor::new(),
            vertical: false,
            flip_x: false,
            flip_y: false,
            rgb_byte_order: false,
            blend_mode: BlendMode::Normal,
            scanline_v: Vec::new(),
            clip_scan_v: Vec::new(),
            add_clip_scan: Vec::new(),
            ready: false,
        }
    }

    /// `Compose`: says where the scanlines go. `dest_rect` is the part of
    /// `dest` that they fill, the first scanline being its top row, or with
    /// `vertical` its left column (its right one with `flip_x`), which is
    /// then filled from the top (from the bottom with `flip_y`).
    #[allow(clippy::too_many_arguments)]
    pub fn compose(
        &mut self,
        dest: &BitmapRef,
        clip_rgn: Option<&AggClipRgn>,
        alpha: f32,
        mask_color: u32,
        dest_rect: &Rect,
        vertical: bool,
        flip_x: bool,
        flip_y: bool,
        rgb_byte_order: bool,
        blend_mode: BlendMode,
    ) {
        self.bitmap = Some(Rc::clone(dest));
        self.clip_rgn = clip_rgn.cloned();
        self.dest_left = dest_rect.left;
        self.dest_top = dest_rect.top;
        self.dest_width = dest_rect.width();
        self.dest_height = dest_rect.height();
        self.alpha = alpha;
        self.mask_color = mask_color;
        self.clip_mask = clip_rgn.and_then(AggClipRgn::get_mask).cloned();
        self.vertical = vertical;
        self.flip_x = flip_x;
        self.flip_y = flip_y;
        self.rgb_byte_order = rgb_byte_order;
        self.blend_mode = blend_mode;
    }

    /// `ComposeScanlineV`: `scanline` is a column of the destination.
    fn compose_scanline_v(&mut self, line: i32, scanline: &[u8]) {
        let Some(bitmap) = self.bitmap.as_ref() else {
            return;
        };
        // Nothing is composed into a bitmap that somebody else is reading
        // or writing at this moment.
        let Ok(mut bitmap) = bitmap.try_borrow_mut() else {
            return;
        };
        let bytes_per_pixel = match usize::try_from(bitmap.bpp() / 8) {
            Ok(bytes_per_pixel) if bytes_per_pixel != 0 => bytes_per_pixel,
            // Not a bitmap that `set_info` accepts.
            _ => return,
        };
        let Ok(dest_height) = usize::try_from(self.dest_height) else {
            return;
        };
        let dest_pitch = i64::from(bitmap.pitch());
        let dest_x = self.dest_left.wrapping_add(if self.flip_x {
            self.dest_width.wrapping_sub(line).wrapping_sub(1)
        } else {
            line
        });
        // Where the first pixel of the column is in the buffer, and the way
        // from a pixel to the next one. The original stops in a CHECK where
        // the first pixel is not in the buffer; here nothing is composed
        // where any pixel of the column is not.
        let mut dest_start =
            i64::from(dest_x) * bytes_per_pixel as i64 + i64::from(self.dest_top) * dest_pitch;
        if self.flip_y {
            dest_start += dest_pitch * (i64::from(self.dest_height) - 1);
        }
        let y_step = if self.flip_y { -dest_pitch } else { dest_pitch };
        let pixel_start =
            |i: usize| -> Option<usize> { usize::try_from(dest_start + y_step * i as i64).ok() };

        let Some(scanline_v) = self.scanline_v.get_mut(..dest_height * bytes_per_pixel) else {
            return;
        };
        {
            let dest_buf = bitmap.buffer();
            for (i, pixel) in scanline_v.chunks_exact_mut(bytes_per_pixel).enumerate() {
                let Some(src) =
                    pixel_start(i).and_then(|start| dest_buf.get(start..start + bytes_per_pixel))
                else {
                    return;
                };
                pixel.copy_from_slice(src);
            }
        }
        let mut has_clip = false;
        if let (Some(clip_mask), Some(clip_rgn)) = (&self.clip_mask, &self.clip_rgn) {
            has_clip = true;
            let clip_box = clip_rgn.get_box();
            let mut clip_pitch = i64::from(clip_mask.pitch());
            let mut clip_start = i64::from(self.dest_top.wrapping_sub(clip_box.top)) * clip_pitch
                + i64::from(dest_x.wrapping_sub(clip_box.left));
            if self.flip_y {
                clip_start += clip_pitch * (i64::from(self.dest_height) - 1);
                clip_pitch = -clip_pitch;
            }
            let Some(clip_scan) = self.clip_scan_v.get_mut(..dest_height) else {
                return;
            };
            let clip_buf = clip_mask.buffer();
            for (i, clip) in clip_scan.iter_mut().enumerate() {
                let Some(src) = usize::try_from(clip_start + clip_pitch * i as i64)
                    .ok()
                    .and_then(|index| clip_buf.get(index))
                else {
                    return;
                };
                *clip = *src;
            }
        }
        do_compose(
            &self.compositor,
            self.src_format,
            self.alpha,
            &mut self.add_clip_scan,
            &mut self.scanline_v,
            scanline,
            self.dest_height,
            if has_clip { &self.clip_scan_v } else { &[] },
        );
        let Some(scanline_v) = self.scanline_v.get(..dest_height * bytes_per_pixel) else {
            return;
        };
        let dest_buf = bitmap.writable_buffer();
        for (i, pixel) in scanline_v.chunks_exact(bytes_per_pixel).enumerate() {
            let Some(dest) =
                pixel_start(i).and_then(|start| dest_buf.get_mut(start..start + bytes_per_pixel))
            else {
                return;
            };
            dest.copy_from_slice(pixel);
        }
    }
}

/// `CFX_AggBitmapComposer::DoCompose`: composites `dest_width` pixels of
/// `src_scan` onto `dest_scan`. An empty `clip_scan` is no clip.
#[allow(clippy::too_many_arguments)]
fn do_compose(
    compositor: &ScanlineCompositor,
    src_format: DibFormat,
    alpha: f32,
    add_clip_scan: &mut [u8],
    dest_scan: &mut [u8],
    src_scan: &[u8],
    dest_width: i32,
    clip_scan: &[u8],
) {
    if dest_width < 0 {
        return;
    }
    let mut clip_scan = clip_scan;
    if alpha != 1.0 {
        if !clip_scan.is_empty() {
            for (add_clip, clip) in add_clip_scan
                .iter_mut()
                .zip(clip_scan)
                .take(dest_width as usize)
            {
                // The conversion of a product above 255 (an alpha above 1)
                // to `uint8_t` is undefined in the original; compiled, it
                // keeps the low byte of the integer part.
                *add_clip = (f32::from(*clip) * alpha) as i32 as u8;
            }
        } else {
            let Some(add_clip) = add_clip_scan.get_mut(..dest_width as usize) else {
                // A CHECK in the original.
                return;
            };
            add_clip.fill(fxsys_roundf(alpha * 255.0) as u8);
        }
        clip_scan = add_clip_scan;
    }
    let clip_scan = if clip_scan.is_empty() {
        None
    } else {
        Some(clip_scan)
    };
    match src_format {
        DibFormat::Mask8bpp => {
            compositor.composite_byte_mask_line(dest_scan, src_scan, dest_width, clip_scan);
        }
        DibFormat::Rgb8bpp => {
            compositor.composite_pal_bitmap_line(dest_scan, src_scan, 0, dest_width, clip_scan);
        }
        DibFormat::Bgr | DibFormat::Bgrx | DibFormat::Bgra => {
            compositor.composite_rgb_bitmap_line(dest_scan, src_scan, dest_width, clip_scan);
        }
        // `SetInfo` is not given these.
        DibFormat::Invalid | DibFormat::Rgb1bpp | DibFormat::Mask1bpp => {}
    }
}

impl ScanlineComposer for AggBitmapComposer {
    /// `SetInfo`
    fn set_info(
        &mut self,
        width: i32,
        _height: i32,
        src_format: DibFormat,
        src_palette: Vec<u32>,
    ) -> bool {
        // DCHECK_NE(src_format, FXDIB_Format::k1bppMask);
        // DCHECK_NE(src_format, FXDIB_Format::k1bppRgb);
        // Nothing of such a source is composed (see `do_compose`).
        self.ready = false;
        self.src_format = src_format;
        let Some(bitmap) = self.bitmap.as_ref() else {
            return false;
        };
        let Ok(bitmap) = bitmap.try_borrow() else {
            return false;
        };
        if !self.compositor.init(
            bitmap.format(),
            src_format,
            &src_palette,
            self.mask_color,
            self.blend_mode,
            self.rgb_byte_order,
        ) {
            return false;
        }
        let bitmap_width = usize::try_from(bitmap.width()).unwrap_or(0);
        let bitmap_height = usize::try_from(bitmap.height()).unwrap_or(0);
        if self.vertical {
            let bytes_per_pixel = usize::try_from(bitmap.bpp() / 8).unwrap_or(0);
            // A column that is longer than the bitmap is high does not lie
            // in it and is not composed: no room is made for more.
            let width = usize::try_from(width).unwrap_or(0).min(bitmap_height);
            self.scanline_v.clear();
            self.scanline_v.resize(bytes_per_pixel * width + 4, 0);
            self.clip_scan_v.clear();
            self.clip_scan_v.resize(bitmap_height, 0);
        }
        if self.alpha != 1.0 {
            self.add_clip_scan.clear();
            self.add_clip_scan.resize(
                if self.vertical {
                    bitmap_height
                } else {
                    bitmap_width
                },
                0,
            );
        }
        self.ready = true;
        true
    }

    /// `ComposeScanline`
    fn compose_scanline(&mut self, line: i32, scanline: &[u8]) {
        if !self.ready {
            return;
        }
        if self.vertical {
            self.compose_scanline_v(line, scanline);
            return;
        }
        let mut clip_scan: &[u8] = &[];
        if let (Some(clip_mask), Some(clip_rgn)) = (&self.clip_mask, &self.clip_rgn) {
            let clip_box = clip_rgn.get_box();
            let clip_line =
                clip_mask.scanline(self.dest_top.wrapping_add(line).wrapping_sub(clip_box.top));
            let Some(clip_line) = usize::try_from(self.dest_left.wrapping_sub(clip_box.left))
                .ok()
                .and_then(|offset| clip_line.get(offset..))
            else {
                // A CHECK in the original.
                return;
            };
            clip_scan = clip_line;
        }
        let Some(bitmap) = self.bitmap.as_ref() else {
            return;
        };
        let Ok(mut bitmap) = bitmap.try_borrow_mut() else {
            return;
        };
        let bpp = bitmap.bpp();
        let dest_scan = bitmap.writable_scanline(line.wrapping_add(self.dest_top));
        if dest_scan.is_empty() {
            // The row is not in the bitmap. The original goes on with a
            // span of nothing, into which nothing can be composed.
            return;
        }
        // `FX_SAFE_UINT32 offset = dest_left_; offset *= bpp; offset /= 8;`
        let Some(offset) = u32::try_from(self.dest_left)
            .ok()
            .and_then(|offset| offset.checked_mul(bpp as u32))
            .map(|offset| offset / 8)
        else {
            return;
        };
        let Some(dest_scan) = dest_scan.get_mut(offset as usize..) else {
            // A CHECK in the original.
            return;
        };
        do_compose(
            &self.compositor,
            self.src_format,
            self.alpha,
            &mut self.add_clip_scan,
            dest_scan,
            scanline,
            self.dest_width,
            clip_scan,
        );
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn device(width: i32, height: i32, format: DibFormat) -> BitmapRef {
        Rc::new(RefCell::new(
            DIBitmap::with_size(width, height, format).unwrap(),
        ))
    }

    #[test]
    fn composes_rows_into_the_rect() {
        let bitmap = device(4, 3, DibFormat::Bgr);
        let mut composer = AggBitmapComposer::new();
        composer.compose(
            &bitmap,
            None,
            1.0,
            0,
            &Rect::new(1, 1, 3, 3),
            false,
            false,
            false,
            false,
            BlendMode::Normal,
        );
        assert!(composer.set_info(2, 2, DibFormat::Bgr, Vec::new()));
        composer.compose_scanline(0, &[1, 2, 3, 4, 5, 6]);
        composer.compose_scanline(1, &[7, 8, 9, 10, 11, 12]);
        let bitmap = bitmap.borrow();
        assert_eq!(&bitmap.scanline(0)[..12], [0; 12]);
        assert_eq!(
            &bitmap.scanline(1)[..12],
            [0, 0, 0, 1, 2, 3, 4, 5, 6, 0, 0, 0]
        );
        assert_eq!(
            &bitmap.scanline(2)[..12],
            [0, 0, 0, 7, 8, 9, 10, 11, 12, 0, 0, 0]
        );
    }

    #[test]
    fn composes_with_alpha_and_a_mask_colour() {
        let bitmap = device(2, 1, DibFormat::Bgr);
        let mut composer = AggBitmapComposer::new();
        composer.compose(
            &bitmap,
            None,
            0.5,
            0xff0000ff,
            &Rect::new(0, 0, 2, 1),
            false,
            false,
            false,
            false,
            BlendMode::Normal,
        );
        assert!(composer.set_info(2, 1, DibFormat::Mask8bpp, Vec::new()));
        composer.compose_scanline(0, &[0xff, 0]);
        // Half of the blue of the mask colour where the mask is set.
        assert_eq!(&bitmap.borrow().scanline(0)[..6], [0x80, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn composes_columns_with_flips() {
        // Scanline 0 is the left column, from the top.
        let compose = |flip_x: bool, flip_y: bool| -> Vec<u8> {
            let bitmap = device(2, 2, DibFormat::Mask8bpp);
            let mut composer = AggBitmapComposer::new();
            composer.compose(
                &bitmap,
                None,
                1.0,
                0xff000000,
                &Rect::new(0, 0, 2, 2),
                true,
                flip_x,
                flip_y,
                false,
                BlendMode::Normal,
            );
            assert!(composer.set_info(2, 2, DibFormat::Mask8bpp, Vec::new()));
            composer.compose_scanline(0, &[10, 20]);
            composer.compose_scanline(1, &[30, 40]);
            let bitmap = bitmap.borrow();
            vec![
                bitmap.scanline(0)[0],
                bitmap.scanline(0)[1],
                bitmap.scanline(1)[0],
                bitmap.scanline(1)[1],
            ]
        };
        assert_eq!(compose(false, false), [10, 30, 20, 40]);
        assert_eq!(compose(true, false), [30, 10, 40, 20]);
        assert_eq!(compose(false, true), [20, 40, 10, 30]);
        assert_eq!(compose(true, true), [40, 20, 30, 10]);
    }

    #[test]
    fn composes_through_the_clip_mask() {
        let bitmap = device(3, 2, DibFormat::Mask8bpp);
        let mut mask = DIBitmap::with_size(2, 2, DibFormat::Mask8bpp).unwrap();
        mask.writable_scanline(0)[..2].copy_from_slice(&[0xff, 0x80]);
        mask.writable_scanline(1)[..2].copy_from_slice(&[0, 0xff]);
        let mut clip_rgn = AggClipRgn::new(3, 2);
        clip_rgn.intersect_mask(1, 0, Rc::new(mask));
        assert_eq!(*clip_rgn.get_box(), Rect::new(1, 0, 3, 2));
        let mut composer = AggBitmapComposer::new();
        composer.compose(
            &bitmap,
            Some(&clip_rgn),
            1.0,
            0xff000000,
            &Rect::new(1, 0, 3, 2),
            false,
            false,
            false,
            false,
            BlendMode::Normal,
        );
        assert!(composer.set_info(2, 2, DibFormat::Mask8bpp, Vec::new()));
        composer.compose_scanline(0, &[0xff, 0xff]);
        composer.compose_scanline(1, &[0xff, 0xff]);
        let bitmap = bitmap.borrow();
        assert_eq!(&bitmap.scanline(0)[..3], [0, 0xff, 0x80]);
        assert_eq!(&bitmap.scanline(1)[..3], [0, 0, 0xff]);
    }

    #[test]
    fn rows_outside_the_bitmap_are_left_out() {
        let bitmap = device(2, 1, DibFormat::Bgr);
        let mut composer = AggBitmapComposer::new();
        // Nothing is composed before `compose` and `set_info`.
        composer.compose_scanline(0, &[1, 2, 3]);
        assert!(!composer.set_info(1, 1, DibFormat::Bgr, Vec::new()));
        composer.compose(
            &bitmap,
            None,
            1.0,
            0,
            &Rect::new(0, 0, 2, 3),
            false,
            false,
            false,
            false,
            BlendMode::Normal,
        );
        composer.compose_scanline(0, &[1, 2, 3, 4, 5, 6]);
        assert_eq!(&bitmap.borrow().scanline(0)[..6], [0; 6]);
        assert!(composer.set_info(2, 3, DibFormat::Bgr, Vec::new()));
        composer.compose_scanline(2, &[1, 2, 3, 4, 5, 6]);
        composer.compose_scanline(-1, &[1, 2, 3, 4, 5, 6]);
        assert_eq!(&bitmap.borrow().scanline(0)[..6], [0; 6]);
        composer.compose_scanline(0, &[1, 2, 3, 4, 5, 6]);
        assert_eq!(&bitmap.borrow().scanline(0)[..6], [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn set_info_refuses_what_the_compositor_refuses() {
        // A device of 8 bits per pixel cannot have the red byte first.
        let bitmap = device(2, 1, DibFormat::Mask8bpp);
        let mut composer = AggBitmapComposer::new();
        composer.compose(
            &bitmap,
            None,
            1.0,
            0,
            &Rect::new(0, 0, 2, 1),
            false,
            false,
            false,
            true,
            BlendMode::Normal,
        );
        assert!(!composer.set_info(2, 1, DibFormat::Bgr, Vec::new()));
        composer.compose_scanline(0, &[1, 2, 3, 4, 5, 6]);
        assert_eq!(&bitmap.borrow().scanline(0)[..2], [0, 0]);
    }
}
