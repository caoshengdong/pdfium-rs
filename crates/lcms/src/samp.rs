//---------------------------------------------------------------------------------
//
//  Little Color Management System
//  Copyright (c) 1998-2026 Marti Maria Saguer
//
// Permission is hereby granted, free of charge, to any person obtaining
// a copy of this software and associated documentation files (the "Software"),
// to deal in the Software without restriction, including without limitation
// the rights to use, copy, modify, merge, publish, distribute, sublicense,
// and/or sell copies of the Software, and to permit persons to whom the Software
// is furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
// EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
// THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE
// LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
// OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION
// WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
//
//---------------------------------------------------------------------------------
//
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmssamp.c

//! Black point detection.

use crate::intrp::MAX_CHANNELS;
use crate::io0::{Profile, ProfileClass};
use crate::pcs::{CieLab, CieXyz, black_by_space, lab_to_xyz};
use crate::xform::{Format, Intent, link_transform};

/// `cmsPERCEPTUAL_BLACK_X`, `cmsPERCEPTUAL_BLACK_Y`, `cmsPERCEPTUAL_BLACK_Z`:
/// V4 perceptual black.
const PERCEPTUAL_BLACK: CieXyz = CieXyz {
    x: 0.00336,
    y: 0.0034731,
    z: 0.00287,
};

impl Profile {
    /// `BlackPointAsDarkerColorant`: uses darker colorants to obtain black
    /// point. This works in the relative colorimetric intent and assumes more
    /// ink results in darker colors. No ink limit is assumed.
    fn black_point_as_darker_colorant(&self, intent: Intent) -> Option<CieXyz> {
        // If the profile does not support input direction, assume Black point
        // 0
        if !self.is_intent_supported(intent) {
            return None;
        }

        // Try to get black by using black colorant
        let space = self.color_space();
        let black = black_by_space(space)?;

        // Lab will be used as the output space, but lab2 will avoid recursion
        let lab2 = Profile::create_lab2()?;

        // Create the transform, a formatter which has n channels and no
        // floating point for its input
        let format = Format::Words(space);
        let mut lut = link_transform(self, format, &lab2, Format::Lab, intent)?;
        lut.optimize_lossless();

        // Convert black to Lab, `Unroll16ToFloat` and
        // `PackLabDoubleFromFloat`
        let mut input = [0.0; MAX_CHANNELS];
        for (value, word) in input.iter_mut().zip(black) {
            *value = f32::from(*word) / 65535.0;
        }
        let out = lut.eval_float(&input);
        let mut lab = CieLab {
            l: f64::from(out[0]) * 100.0,
            a: f64::from(out[1]) * 255.0 - 128.0,
            b: f64::from(out[2]) * 255.0 - 128.0,
        };
        lab.l = if lab.l > 95.0 {
            0.0 // for synthetical negative profiles
        } else {
            lab.l.clamp(0.0, 50.0)
        };

        // Convert from Lab (which is now clipped) to XYZ.
        Some(lab_to_xyz(&lab))
    }

    /// `cmsDetectBlackPoint`; zero where the original fails.
    ///
    /// For a profile that is not a table for output, as the built-in one of
    /// sRGB is not, `cmsDetectDestinationBlackPoint` does the same.
    pub(crate) fn detect_black_point(&self, intent: Intent) -> CieXyz {
        // Make sure the device class is adequate
        let class = self.device_class();
        if [
            ProfileClass::LINK,
            ProfileClass::ABSTRACT,
            ProfileClass::NAMED_COLOR,
        ]
        .contains(&class)
        {
            return CieXyz::default();
        }

        // v4 + perceptual & saturation intents does have its own black point,
        // and it is well specified enough to use it. Black point tag is
        // deprecated in V4.
        if self.encoded_icc_version() >= 0x4000000 && intent != Intent::RelativeColorimetric {
            // Matrix shaper share MRC & perceptual intents
            if self.is_matrix_shaper() {
                return self
                    .black_point_as_darker_colorant(Intent::RelativeColorimetric)
                    .unwrap_or_default();
            }
            // Get Perceptual black out of v4 profiles. That is fixed for
            // perceptual & saturation intents
            return PERCEPTUAL_BLACK;
        }

        // Nope, compute BP using current intent.
        self.black_point_as_darker_colorant(intent)
            .unwrap_or_default()
    }
}
