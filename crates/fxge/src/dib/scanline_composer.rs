// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/dib/scanlinecomposer_iface.h

//! `ScanlineComposerIface`: what the scanlines of a stretched image are
//! given to.

use super::fx_dib::DibFormat;

/// `ScanlineComposerIface`
pub trait ScanlineComposer {
    /// `ComposeScanline`
    fn compose_scanline(&mut self, line: i32, scanline: &[u8]);

    /// `SetInfo`: `src_format` cannot be k1bppMask or k1bppRgb.
    fn set_info(
        &mut self,
        width: i32,
        height: i32,
        src_format: DibFormat,
        src_palette: Vec<u32>,
    ) -> bool;
}
