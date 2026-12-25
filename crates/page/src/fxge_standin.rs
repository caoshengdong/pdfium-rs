// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The few things the colour code needs from `fxge`: the colour structs of
//! `fx_dib.h` and the CMYK to sRGB conversion with Adobe's table. The module
//! once stood in for them, hence its name.

pub use fxge::dib::cmyk_to_srgb::{adobe_cmyk_to_standard_rgb, adobe_cmyk_to_standard_rgb_f};
pub use fxge::dib::fx_dib::{ColorRef, LabStruct, RgbStruct, decode_lab, fxsys_bgr};
