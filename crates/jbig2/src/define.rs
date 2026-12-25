// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_define.h

/// `JBig2RegionInfo`: the region segment information field (7.4.1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RegionInfo {
    pub width: i32,
    pub height: i32,
    pub x: i32,
    pub y: i32,
    pub flags: u8,
}

/// `kJBig2OOB`
pub const JBIG2_OOB: i32 = 1;

// Somewhat arbitrary limits to limit damage done by malicious inputs.
// Should be well above what's found in real-world files.

/// `kJBig2MaxReferredSegmentCount`
pub const JBIG2_MAX_REFERRED_SEGMENT_COUNT: i32 = 64;
/// `kJBig2MaxExportSymbols`
pub const JBIG2_MAX_EXPORT_SYMBOLS: u32 = 1 << 20;
/// `kJBig2MaxNewSymbols`
pub const JBIG2_MAX_NEW_SYMBOLS: u32 = 1 << 20;
/// `kJBig2MaxPatternIndex`
pub const JBIG2_MAX_PATTERN_INDEX: u32 = 65535;
/// `kJBig2MaxImageSize`
pub const JBIG2_MAX_IMAGE_SIZE: i32 = 65535;
