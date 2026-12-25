// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_transferfuncdib.cpp,
// cpdf_transferfuncdib.h

//! `CPDF_TransferFuncDIB`: a bitmap whose colours go through a transfer
//! function.

use std::cell::{Ref, RefCell};
use std::rc::Rc;

use fxge::calculate_pitch::calculate_pitch32;
use fxge::dib::dibbase::PLATFORM_RGB_FORMAT;
use fxge::dib::{
    DIBBase, DibFormat, DibSource, DibSpan, PaletteSpan, Scanline, fxargb_b, fxargb_g, fxargb_r,
};

use crate::transferfunc::TransferFunc;

/// The bytes of a pixel of `PLATFORM_RGB_FORMAT`.
const PLATFORM_RGB_COMPS: usize = PLATFORM_RGB_FORMAT.comps() as usize;

/// `CPDF_TransferFuncDIB`
pub struct TransferFuncDib {
    src: DibSource,
    transfer_func: Rc<TransferFunc>,
    format: DibFormat,
    pitch: u32,
    scanline: RefCell<Vec<u8>>,
}

impl std::fmt::Debug for TransferFuncDib {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TransferFuncDib")
            .field("format", &self.format)
            .field("width", &self.src.width())
            .field("height", &self.src.height())
            .finish_non_exhaustive()
    }
}

/// Bit `col` of a line.
fn is_on(src: &[u8], col: usize) -> bool {
    src.get(col / 8)
        .is_some_and(|byte| byte & (1 << (7 - col % 8)) != 0)
}

impl TransferFuncDib {
    /// `CPDF_TransferFuncDIB::CPDF_TransferFuncDIB`. `None` for a bitmap
    /// that is so wide that a line cannot be made, where PDFium stops the
    /// program.
    pub fn new(src: DibSource, transfer_func: Rc<TransferFunc>) -> Option<TransferFuncDib> {
        // `GetDestFormat`
        let format = if src.is_mask_format() {
            DibFormat::Mask8bpp
        } else if src.is_alpha_format() {
            DibFormat::Bgra
        } else {
            PLATFORM_RGB_FORMAT
        };
        let pitch = calculate_pitch32(format.bpp(), src.width())?;
        Some(TransferFuncDib {
            src,
            transfer_func,
            format,
            pitch,
            scanline: RefCell::new(vec![0; pitch as usize]),
        })
    }

    /// `CPDF_TransferFuncDIB::TranslateScanline`
    fn translate_scanline(&self, src: &[u8], scanline: &mut [u8]) {
        let r_samples = self.transfer_func.get_samples_r();
        let g_samples = self.transfer_func.get_samples_g();
        let b_samples = self.transfer_func.get_samples_b();
        // `MakePlatformRGBStruct` of the samples for these three values, in
        // the order of the bytes.
        let translate = |red: u8, green: u8, blue: u8| {
            [
                b_samples[usize::from(blue)],
                g_samples[usize::from(green)],
                r_samples[usize::from(red)],
            ]
        };
        let width = self.src.width().max(0) as usize;
        match self.src.format() {
            DibFormat::Invalid => {}
            DibFormat::Rgb1bpp => {
                let color0 = translate(0, 0, 0);
                let color1 = translate(255, 255, 255);
                let dest = scanline.as_chunks_mut::<PLATFORM_RGB_COMPS>().0;
                for (i, output) in dest.iter_mut().take(width).enumerate() {
                    output[..3].copy_from_slice(if is_on(src, i) { &color1 } else { &color0 });
                }
            }
            DibFormat::Mask1bpp => {
                for (i, output) in scanline.iter_mut().take(width).enumerate() {
                    *output = r_samples[if is_on(src, i) { 255 } else { 0 }];
                }
            }
            DibFormat::Rgb8bpp => {
                let palette = self.src.palette();
                let dest = scanline.as_chunks_mut::<PLATFORM_RGB_COMPS>().0;
                for (input, output) in src.iter().take(width).zip(dest) {
                    let color = if palette.is_empty() {
                        translate(*input, *input, *input)
                    } else {
                        let argb = palette.get(usize::from(*input)).copied().unwrap_or(0);
                        // As in the original, blue goes through the table
                        // for red and comes out as red, and the reverse.
                        translate(fxargb_b(argb), fxargb_g(argb), fxargb_r(argb))
                    };
                    output[..3].copy_from_slice(&color);
                }
            }
            DibFormat::Mask8bpp => {
                for (input, output) in src.iter().take(width).zip(scanline) {
                    *output = r_samples[usize::from(*input)];
                }
            }
            DibFormat::Bgr | DibFormat::Bgrx => {
                let src = src.chunks_exact(self.src.format().comps() as usize);
                let dest = scanline.as_chunks_mut::<PLATFORM_RGB_COMPS>().0;
                for (input, output) in src.take(width).zip(dest) {
                    output[..3].copy_from_slice(&translate(input[2], input[1], input[0]));
                }
            }
            DibFormat::Bgra => {
                let dest = scanline.as_chunks_mut::<4>().0;
                for (input, output) in src.as_chunks::<4>().0.iter().take(width).zip(dest) {
                    output[..3].copy_from_slice(&translate(input[2], input[1], input[0]));
                    output[3] = input[3];
                }
            }
        }
    }
}

impl DIBBase for TransferFuncDib {
    fn width(&self) -> i32 {
        self.src.width()
    }

    fn height(&self) -> i32 {
        self.src.height()
    }

    fn pitch(&self) -> u32 {
        self.pitch
    }

    fn format(&self) -> DibFormat {
        self.format
    }

    fn palette(&self) -> PaletteSpan<'_> {
        DibSpan::Plain(&[])
    }

    /// `CPDF_TransferFuncDIB::GetScanline`. The line that was returned last
    /// must be let go before the next is asked for.
    fn get_scanline(&self, line: i32) -> Scanline<'_> {
        self.translate_scanline(
            &self.src.get_scanline(line),
            &mut self.scanline.borrow_mut(),
        );
        DibSpan::Cell(Ref::map(self.scanline.borrow(), Vec::as_slice))
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.

    use fxge::dib::DIBitmap;

    use super::*;

    /// Red + 1, green + 2, blue + 3.
    fn transfer_func() -> Rc<TransferFunc> {
        let add = |n: u8| std::array::from_fn(|i| (i as u8).wrapping_add(n));
        Rc::new(TransferFunc::new(false, add(1), add(2), add(3)))
    }

    /// The first bytes of the line that a line of a bitmap becomes.
    fn translate(
        width: i32,
        format: DibFormat,
        line: &[u8],
        palette: &[u32],
    ) -> (DibFormat, Vec<u8>) {
        let mut bitmap = DIBitmap::with_size(width, 1, format).unwrap();
        bitmap.set_palette(palette);
        bitmap.writable_scanline(0)[..line.len()].copy_from_slice(line);
        let dib = transfer_func().translate_image(Rc::new(bitmap)).unwrap();
        assert_eq!((dib.width(), dib.height()), (width, 1));
        assert!(!dib.has_palette());
        let bytes = width as usize * dib.format().comps() as usize;
        let line = dib.get_scanline(0)[..bytes].to_vec();
        (dib.format(), line)
    }

    #[test]
    fn one_bit() {
        assert_eq!(
            translate(2, DibFormat::Rgb1bpp, &[0x40], &[]),
            (DibFormat::Bgr, vec![3, 2, 1, 2, 1, 0])
        );
        assert_eq!(
            translate(3, DibFormat::Mask1bpp, &[0x40], &[]),
            (DibFormat::Mask8bpp, vec![1, 0, 1])
        );
    }

    #[test]
    fn eight_bits() {
        assert_eq!(
            translate(1, DibFormat::Rgb8bpp, &[7], &[]),
            (DibFormat::Bgr, vec![10, 9, 8])
        );
        let mut palette = [0; 256];
        palette[7] = 0xff102030;
        assert_eq!(
            translate(1, DibFormat::Rgb8bpp, &[7], &palette),
            (DibFormat::Bgr, vec![0x13, 0x22, 0x31])
        );
        assert_eq!(
            translate(2, DibFormat::Mask8bpp, &[7, 255], &[]),
            (DibFormat::Mask8bpp, vec![8, 0])
        );
    }

    #[test]
    fn colors() {
        assert_eq!(
            translate(1, DibFormat::Bgr, &[30, 20, 10], &[]),
            (DibFormat::Bgr, vec![33, 22, 11])
        );
        assert_eq!(
            translate(1, DibFormat::Bgrx, &[30, 20, 10, 99], &[]),
            (DibFormat::Bgr, vec![33, 22, 11])
        );
        assert_eq!(
            translate(1, DibFormat::Bgra, &[30, 20, 10, 99], &[]),
            (DibFormat::Bgra, vec![33, 22, 11, 99])
        );
    }
}
