// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/dib/cfx_bitmapstorer.cpp, cfx_bitmapstorer.h

//! `CFX_BitmapStorer`: keeps the scanlines it is given in a bitmap.

use super::dibitmap::DIBitmap;
use super::fx_dib::DibFormat;
use super::scanline_composer::ScanlineComposer;

/// `CFX_BitmapStorer`
#[derive(Debug, Default)]
pub struct BitmapStorer {
    bitmap: Option<DIBitmap>,
}

impl BitmapStorer {
    /// `CFX_BitmapStorer::CFX_BitmapStorer`
    pub fn new() -> Self {
        Self::default()
    }

    /// `GetBitmap`
    pub fn bitmap(&self) -> Option<&DIBitmap> {
        self.bitmap.as_ref()
    }

    /// `Detach`
    pub fn detach(&mut self) -> Option<DIBitmap> {
        self.bitmap.take()
    }

    /// `Replace`
    pub fn replace(&mut self, bitmap: Option<DIBitmap>) {
        self.bitmap = bitmap;
    }
}

impl ScanlineComposer for BitmapStorer {
    fn compose_scanline(&mut self, line: i32, scanline: &[u8]) {
        let Some(bitmap) = self.bitmap.as_mut() else {
            return;
        };
        let dest_buf = bitmap.writable_scanline(line);
        if !dest_buf.is_empty() {
            let n = dest_buf.len().min(scanline.len());
            dest_buf[..n].copy_from_slice(&scanline[..n]);
        }
    }

    fn set_info(
        &mut self,
        width: i32,
        height: i32,
        src_format: DibFormat,
        src_palette: Vec<u32>,
    ) -> bool {
        // DCHECK_NE(src_format, FXDIB_Format::k1bppMask);
        // DCHECK_NE(src_format, FXDIB_Format::k1bppRgb);
        let mut bitmap = DIBitmap::new();
        if !bitmap.create(width, height, src_format) {
            return false;
        }

        if !src_palette.is_empty() {
            bitmap.take_palette(src_palette);
        }

        self.bitmap = Some(bitmap);
        true
    }
}
