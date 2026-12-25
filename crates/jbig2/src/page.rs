// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_page.h

/// `JBig2PageInfo`: the page information segment (7.4.8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PageInfo {
    pub width: u32,
    pub height: u32,
    pub resolution_x: u32,
    pub resolution_y: u32,
    /// Page segment flags, bit 2.
    pub default_pixel_value: bool,
    pub is_striped: bool,
    pub max_stripe_size: u16,
}
