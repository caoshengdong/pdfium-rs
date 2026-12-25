// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_pattern_dict.cpp,
// jbig2_pattern_dict.h

use crate::image::Image;

/// `CJBig2_PatternDict`: the patterns of a pattern dictionary segment, all of
/// one size.
#[derive(Debug)]
pub struct PatternDict {
    /// `NUMPATS`
    pub numpats: u32,
    /// `HDPATS`
    pub hdpats: Vec<Image>,
}

impl PatternDict {
    /// The C++ constructor makes `dict_size` empty slots that the decoder
    /// then fills; here the decoder hands over the patterns it has made.
    pub fn new(hdpats: Vec<Image>) -> Self {
        Self {
            numpats: hdpats.len() as u32,
            hdpats,
        }
    }
}
