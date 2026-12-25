// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_transferfunc.cpp,
// cpdf_transferfunc.h

//! `CPDF_TransferFunc`: a transfer function (/TR of a graphics state) as a
//! table for each of red, green and blue.
//!
//! What makes the tables from the functions of the PDF file is
//! `CPDF_DocRenderData::CreateTransferFunc`, which belongs to the renderer.

use std::rc::Rc;

use fxge::dib::{
    ColorRef, DibSource, fxsys_bgr, fxsys_get_b_value, fxsys_get_g_value, fxsys_get_r_value,
};

use crate::transferfuncdib::TransferFuncDib;

/// `CPDF_TransferFunc::kChannelSampleSize`
pub const CHANNEL_SAMPLE_SIZE: usize = 256;

/// The table of a channel.
pub type Samples = [u8; CHANNEL_SAMPLE_SIZE];

/// `CPDF_TransferFunc`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferFunc {
    identity: bool,
    samples_r: Box<Samples>,
    samples_g: Box<Samples>,
    samples_b: Box<Samples>,
}

impl TransferFunc {
    /// `CPDF_TransferFunc::CPDF_TransferFunc`. `identity` says that the
    /// tables change nothing.
    pub fn new(
        identity: bool,
        samples_r: Samples,
        samples_g: Samples,
        samples_b: Samples,
    ) -> TransferFunc {
        TransferFunc {
            identity,
            samples_r: Box::new(samples_r),
            samples_g: Box::new(samples_g),
            samples_b: Box::new(samples_b),
        }
    }

    /// `CPDF_TransferFunc::TranslateColor`
    pub fn translate_color(&self, colorref: ColorRef) -> ColorRef {
        fxsys_bgr(
            self.samples_b[usize::from(fxsys_get_b_value(colorref))],
            self.samples_g[usize::from(fxsys_get_g_value(colorref))],
            self.samples_r[usize::from(fxsys_get_r_value(colorref))],
        )
    }

    /// `CPDF_TransferFunc::TranslateImage`: the image with its colours
    /// changed, line by line as they are asked for.
    pub fn translate_image(self: &Rc<Self>, src: DibSource) -> Option<DibSource> {
        TransferFuncDib::new(src, Rc::clone(self)).map(|dib| Rc::new(dib) as DibSource)
    }

    /// `CPDF_TransferFunc::GetSamplesR`
    pub fn get_samples_r(&self) -> &Samples {
        &self.samples_r
    }

    /// `CPDF_TransferFunc::GetSamplesG`
    pub fn get_samples_g(&self) -> &Samples {
        &self.samples_g
    }

    /// `CPDF_TransferFunc::GetSamplesB`
    pub fn get_samples_b(&self) -> &Samples {
        &self.samples_b
    }

    /// `CPDF_TransferFunc::GetIdentity`
    pub fn get_identity(&self) -> bool {
        self.identity
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translate_color() {
        let add = |n: u8| std::array::from_fn(|i| (i as u8).wrapping_add(n));
        let func = TransferFunc::new(false, add(1), add(2), add(3));
        assert!(!func.get_identity());
        assert_eq!(
            func.translate_color(fxsys_bgr(30, 20, 10)),
            fxsys_bgr(33, 22, 11)
        );
        assert_eq!(func.get_samples_r()[0], 1);
        assert_eq!(func.get_samples_g()[0], 2);
        assert_eq!(func.get_samples_b()[255], 2);
    }
}
