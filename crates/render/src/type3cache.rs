// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/render/cpdf_type3cache.cpp, cpdf_type3cache.h

//! `CPDF_Type3Cache`: the bitmaps of the glyphs of a Type 3 font whose
//! glyphs are images, at the sizes they are drawn in.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use font::Font;
use fxcrt::system::fxsys_roundf;
use fxcrt::{Matrix, Point};
use fxge::dib::{DIBitmap, ResampleOptions};
use fxge::font_glyph_bitmap::GlyphBitmap;

use crate::type3glyphmap::Type3GlyphMap;

/// `CPDF_Type3Cache::SizeKey`
type SizeKey = [i32; 4];

/// `IsScanLine1bpp`
fn is_scan_line_1bpp(line: &[u8], width: usize) -> bool {
    let (full, rest) = line.split_at_checked(width / 8).unwrap_or((line, &[]));
    if full.iter().any(|val| *val != 0) {
        return true;
    }
    let used_bits = width % 8;
    used_bits != 0 && rest.first().copied().unwrap_or(0) & (0xff_u32 << (8 - used_bits)) as u8 != 0
}

/// `IsScanLine8bpp`
fn is_scan_line_8bpp(line: &[u8], width: usize) -> bool {
    line.iter().take(width).any(|val| *val > 0x40)
}

/// `IsScanLineBpp`
fn is_scan_line_bpp(bpp: i32, line: &[u8], width: usize) -> bool {
    match bpp {
        1 => is_scan_line_1bpp(line, width),
        ..=8 => is_scan_line_8bpp(line, width),
        _ => is_scan_line_8bpp(line, width * (bpp / 8) as usize),
    }
}

/// `DetectFirstScan`: the first line that has something in it.
fn detect_first_scan(bitmap: &DIBitmap) -> Option<i32> {
    (0..bitmap.height())
        .find(|i| is_scan_line_bpp(bitmap.bpp(), bitmap.scanline(*i), bitmap.width() as usize))
}

/// `DetectLastScan`
fn detect_last_scan(bitmap: &DIBitmap) -> Option<i32> {
    (0..bitmap.height())
        .rfind(|i| is_scan_line_bpp(bitmap.bpp(), bitmap.scanline(*i), bitmap.width() as usize))
}

/// `CPDF_Type3Cache`
pub struct Type3Cache {
    font: Rc<Font>,
    size_map: RefCell<BTreeMap<SizeKey, Type3GlyphMap>>,
}

impl Type3Cache {
    /// `CPDF_Type3Cache(CPDF_Type3Font* font)`. A font that is no Type 3
    /// font has no glyphs here.
    pub fn new(font: Rc<Font>) -> Self {
        Type3Cache {
            font,
            size_map: RefCell::default(),
        }
    }

    /// `CPDF_Type3Cache::LoadGlyphBitmap`: the bitmap of a glyph whose
    /// content is an image, with `matrix` from the glyph to the device. What
    /// the matrix moves is not looked at.
    pub fn load_glyph_bitmap(&self, charcode: u32, matrix: &Matrix) -> Option<Rc<GlyphBitmap>> {
        let key = [matrix.a, matrix.b, matrix.c, matrix.d].map(|v| fxsys_roundf(v * 10000.0));
        let mut size_map = self.size_map.borrow_mut();
        let size_cache = size_map.entry(key).or_default();
        if let Some(existing) = size_cache.get_bitmap(charcode) {
            return Some(existing);
        }

        let bitmap = Rc::new(self.render_glyph(size_cache, charcode, matrix)?);
        size_cache.set_bitmap(charcode, Rc::clone(&bitmap));
        Some(bitmap)
    }

    /// `CPDF_Type3Cache::RenderGlyph`
    fn render_glyph(
        &self,
        size: &mut Type3GlyphMap,
        charcode: u32,
        matrix: &Matrix,
    ) -> Option<GlyphBitmap> {
        let type3_char = self.font.as_type3_font()?.load_char(charcode)?;
        let bitmap = type3_char.get_bitmap()?;

        let text_matrix = Matrix::new(matrix.a, matrix.b, matrix.c, matrix.d, 0.0, 0.0);
        let image_matrix = type3_char.matrix() * text_matrix;

        let mut res_bitmap = None;
        let mut left = 0;
        let mut top = 0;
        if image_matrix.b.abs() < image_matrix.a.abs() / 100.0
            && image_matrix.c.abs() < image_matrix.d.abs() / 100.0
        {
            let top_line = detect_first_scan(&bitmap);
            let bottom_line = detect_last_scan(&bitmap);
            if top_line == Some(0) && bottom_line == Some(bitmap.height() - 1) {
                let mut top_y = image_matrix.d + image_matrix.f;
                let mut bottom_y = image_matrix.f;
                let flipped = top_y > bottom_y;
                if flipped {
                    std::mem::swap(&mut top_y, &mut bottom_y);
                }
                let (top_line, bottom_line) = size.adjust_blue(top_y, bottom_y);
                let height = if flipped {
                    top_line.checked_sub(bottom_line)?
                } else {
                    bottom_line.checked_sub(top_line)?
                };

                res_bitmap =
                    bitmap.stretch_to(image_matrix.a as i32, height, &ResampleOptions::new(), None);
                top = top_line;
                left = if image_matrix.a < 0.0 {
                    fxsys_roundf(image_matrix.e + image_matrix.a)
                } else {
                    fxsys_roundf(image_matrix.e)
                };
            }
        }
        let res_bitmap = match res_bitmap {
            Some(bitmap) => bitmap,
            None => {
                let (transformed, result_left, result_top) = bitmap.transform_to(&image_matrix);
                left = result_left;
                top = result_top;
                transformed?
            }
        };
        Some(GlyphBitmap::new(
            Point::new(left, top.wrapping_neg()),
            res_bitmap,
        ))
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use fxge::dib::DibFormat;

    use super::*;

    #[test]
    fn scans() {
        assert!(is_scan_line_1bpp(&[0, 0x10], 12));
        assert!(!is_scan_line_1bpp(&[0, 0x0f], 12));
        assert!(!is_scan_line_1bpp(&[0, 0xff], 8));
        assert!(is_scan_line_bpp(24, &[0, 0, 0, 0, 0, 0x41], 2));
        assert!(!is_scan_line_bpp(24, &[0, 0, 0, 0, 0, 0x40], 2));
        assert!(!is_scan_line_bpp(8, &[0, 0, 0x41], 2));

        let mut bitmap = DIBitmap::with_size(4, 4, DibFormat::Mask8bpp).unwrap();
        assert_eq!(detect_first_scan(&bitmap), None);
        assert_eq!(detect_last_scan(&bitmap), None);
        bitmap.writable_scanline(1)[3] = 0xff;
        bitmap.writable_scanline(2)[0] = 0xff;
        assert_eq!(detect_first_scan(&bitmap), Some(1));
        assert_eq!(detect_last_scan(&bitmap), Some(2));
    }
}
