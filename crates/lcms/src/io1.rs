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
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmsio1.c

//! What a profile does to colours, as a pipeline: reads tags using low-level
//! functions, provides necessary glue code to adapt versions, etc.

use std::rc::Rc;

use crate::gamma::ToneCurve;
use crate::io0::{ColorSpace, Profile, ProfileClass, Signature, tag};
use crate::lut::{Pipeline, Stage, StageData};
use crate::mtrx::Mat3;
use crate::pcs::{D50_XYZ, MAX_ENCODEABLE_XYZ};
use crate::types::type_sig;
use crate::xform::Intent;

/// `InpAdj`: factor to convert from 1.15 fixed point to 0..1.0 range.
const INP_ADJ: f64 = 1.0 / MAX_ENCODEABLE_XYZ;
/// `OutpAdj`: the factor for the other direction.
const OUTP_ADJ: f64 = MAX_ENCODEABLE_XYZ;

/// `Device2PCS16`
fn device_to_pcs16(intent: Intent) -> Signature {
    match intent {
        Intent::Perceptual => tag::A_TO_B0,
        Intent::RelativeColorimetric => tag::A_TO_B1,
        Intent::Saturation => tag::A_TO_B2,
    }
}

/// `Device2PCSFloat`
fn device_to_pcs_float(intent: Intent) -> Signature {
    match intent {
        Intent::Perceptual => tag::D_TO_B0,
        Intent::RelativeColorimetric => tag::D_TO_B1,
        Intent::Saturation => tag::D_TO_B2,
    }
}

impl Profile {
    /// `ReadICCMatrixRGB2XYZ`: the colorants as a matrix.
    fn read_icc_matrix_rgb_to_xyz(&self) -> Option<Mat3> {
        let red = self.read_xyz(tag::RED_COLORANT)?;
        let green = self.read_xyz(tag::GREEN_COLORANT)?;
        let blue = self.read_xyz(tag::BLUE_COLORANT)?;
        Some(Mat3([
            [red.x, green.x, blue.x],
            [red.y, green.y, blue.y],
            [red.z, green.z, blue.z],
        ]))
    }

    /// The three curves of an RGB profile.
    fn read_shapes(&self) -> Option<[Rc<ToneCurve>; 3]> {
        Some([
            self.read_curve(tag::RED_TRC)?,
            self.read_curve(tag::GREEN_TRC)?,
            self.read_curve(tag::BLUE_TRC)?,
        ])
    }

    /// `BuildGrayInputMatrixPipeline`
    fn build_gray_input_matrix_pipeline(&self) -> Option<Pipeline> {
        let gray_trc = self.read_curve(tag::GRAY_TRC)?;
        let mut lut = Pipeline::alloc(1, 3)?;
        if self.pcs() == ColorSpace::LAB {
            // In this case we implement the profile as an identity matrix plus
            // 3 tone curves
            let empty_tab = Rc::new(ToneCurve::build_tabulated16(vec![0x8080, 0x8080])?);
            lut.insert_at_end(Stage::alloc_matrix(3, 1, vec![1.0; 3], None)?)?;
            let curves = vec![gray_trc, empty_tab.clone(), empty_tab];
            lut.insert_at_end(Stage::alloc_tone_curves(curves)?)?;
        } else {
            let gray_input_matrix = vec![
                INP_ADJ * D50_XYZ.x,
                INP_ADJ * D50_XYZ.y,
                INP_ADJ * D50_XYZ.z,
            ];
            lut.insert_at_end(Stage::alloc_tone_curves(vec![gray_trc])?)?;
            lut.insert_at_end(Stage::alloc_matrix(3, 1, gray_input_matrix, None)?)?;
        }
        Some(lut)
    }

    /// `BuildRGBInputMatrixShaper`
    fn build_rgb_input_matrix_shaper(&self) -> Option<Pipeline> {
        // XYZ PCS in encoded in 1.15 format, and the matrix output comes in
        // 0..0xffff range, so we need to adjust the output by a factor of
        // (0x10000/0xffff) to put data in a 1.16 range, and then a >> 1 to
        // obtain 1.15. The total factor is (65536.0)/(65535.0*2)
        let mat = self.read_icc_matrix_rgb_to_xyz()?.scaled(INP_ADJ);
        let shapes = self.read_shapes()?;
        let mut lut = Pipeline::alloc(3, 3)?;
        lut.insert_at_end(Stage::alloc_tone_curves(shapes.into())?)?;
        lut.insert_at_end(Stage::alloc_matrix3(&mat, None))?;

        // Note that it is certainly possible a single profile would have a LUT
        // based tag for output working in lab and a matrix-shaper for the
        // fallback cases. This is not allowed by the spec, but this code is
        // tolerant to those cases
        if self.pcs() == ColorSpace::LAB {
            lut.insert_at_end(Stage::alloc_xyz_to_lab())?;
        }
        Some(lut)
    }

    /// `_cmsReadFloatInputTag` and `_cmsReadFloatDevicelinkTag`, which are the
    /// same: a `DToBx` tag, adjusting the encoding of Lab or XYZ if needed.
    fn read_float_input_tag(&self, tag_float: Signature) -> Option<Pipeline> {
        let (_, mut lut) = self.read_pipeline(tag_float)?;

        // input and output of transform are in lcms 0..1 encoding. If XYZ or
        // Lab spaces are used, these need to be normalized into the
        // appropriate ranges (Lab = 100,0,0, XYZ=1.0,1.0,1.0)
        match self.color_space() {
            ColorSpace::LAB => lut.insert_at_begin(Stage::normalize_to_lab_float())?,
            ColorSpace::XYZ => lut.insert_at_begin(Stage::normalize_to_xyz_float())?,
            _ => {}
        }
        match self.pcs() {
            ColorSpace::LAB => lut.insert_at_end(Stage::normalize_from_lab_float())?,
            ColorSpace::XYZ => lut.insert_at_end(Stage::normalize_from_xyz_float())?,
            _ => {}
        }
        Some(lut)
    }

    /// `_cmsReadInputLUT`: a new pipeline for the profile used as input. All
    /// stuff dependent of version, etc is adjusted here in order to create a
    /// LUT that takes care of all those details.
    ///
    /// Profiles of named colours are not supported.
    pub(crate) fn read_input_lut(&self, intent: Intent) -> Option<Pipeline> {
        if self.device_class() == ProfileClass::NAMED_COLOR {
            return None;
        }
        let tag_float = device_to_pcs_float(intent);
        // Float tag takes precedence
        if self.is_tag(tag_float) {
            // Floating point LUT are always V4, but the encoding range is no
            // longer 0..1.0, so we need to add an stage depending on the color
            // space
            return self.read_float_input_tag(tag_float);
        }

        // Revert to perceptual if no tag is found
        let mut tag16 = device_to_pcs16(intent);
        if !self.is_tag(tag16) {
            tag16 = tag::A_TO_B0;
        }

        // Is there any LUT-Based table?
        if self.is_tag(tag16) {
            // Check profile version and LUT type. Do the necessary adjustments
            // if needed
            let (original_type, mut lut) = self.read_pipeline(tag16)?;

            // We need to adjust data only for Lab16 on output
            if original_type != type_sig::LUT16 || self.pcs() != ColorSpace::LAB {
                return Some(lut);
            }
            // If the input is Lab, add also a conversion at the begin
            if self.color_space() == ColorSpace::LAB {
                lut.insert_at_begin(Stage::alloc_lab_v4_to_v2())?;
            }
            // Add a matrix for conversion V2 to V4 Lab PCS
            lut.insert_at_end(Stage::alloc_lab_v2_to_v4())?;
            return Some(lut);
        }

        // Lut was not found, try to create a matrix-shaper. Check if this is a
        // grayscale profile.
        if self.color_space() == ColorSpace::GRAY {
            // if so, build appropriate conversion tables. The tables are the
            // PCS iluminant, scaled across GrayTRC
            return self.build_gray_input_matrix_pipeline();
        }
        // Not gray, create a normal matrix-shaper
        self.build_rgb_input_matrix_shaper()
    }

    /// `_cmsReadOutputLUT`, for the only profile that is ever used for output,
    /// the built-in one for sRGB: `BuildRGBOutputMatrixShaper`. `None` for
    /// profiles with curves of another kind.
    pub(crate) fn read_output_lut(&self) -> Option<Pipeline> {
        // XYZ PCS in encoded in 1.15 format, and the matrix input should come
        // in 0..0xffff range, so we need to adjust the input by a << 1 to
        // obtain a 1.16 fixed and then by a factor of (0xffff/0x10000) to put
        // data in 0..0xffff range. Total factor is (2.0*65535.0)/65536.0;
        let inv = self.read_icc_matrix_rgb_to_xyz()?.inverse()?;
        let inv = inv.scaled(OUTP_ADJ);
        let shapes = self.read_shapes()?;
        let mut inv_shapes = Vec::with_capacity(3);
        for shape in &shapes {
            inv_shapes.push(Rc::new(shape.reverse()?));
        }
        let mut lut = Pipeline::alloc(3, 3)?;
        if self.pcs() == ColorSpace::LAB {
            lut.insert_at_end(Stage::alloc_lab_to_xyz())?;
        }
        lut.insert_at_end(Stage::alloc_matrix3(&inv, None))?;
        lut.insert_at_end(Stage::alloc_tone_curves(inv_shapes)?)?;
        Some(lut)
    }

    /// `_cmsReadDevicelinkLUT`: the same for a device link, or for an abstract
    /// profile. A matrix-shaper cannot be obtained on that device class. The
    /// tag name here may default to AToB0.
    pub(crate) fn read_devicelink_lut(&self, intent: Intent) -> Option<Pipeline> {
        // Float tag takes precedence
        let tag_float = device_to_pcs_float(intent);
        if self.is_tag(tag_float) {
            // Floating point LUT are always V4
            return self.read_float_input_tag(tag_float);
        }
        if self.is_tag(tag::D_TO_B0) {
            return self.read_pipeline(tag::D_TO_B0).map(|(_, lut)| lut);
        }

        // Is there any LUT-Based table?
        let mut tag16 = device_to_pcs16(intent);
        if !self.is_tag(tag16) {
            tag16 = tag::A_TO_B0;
        }

        // Check profile version and LUT type. Do the necessary adjustments if
        // needed
        let (original_type, mut lut) = self.read_pipeline(tag16)?;

        // Now it is time for a controversial stuff. I found that for 3D LUTS
        // using Lab used as indexer space, trilinear interpolation should be
        // used
        if self.pcs() == ColorSpace::LAB {
            change_interpolation_to_trilinear(&mut lut);
        }

        // We need to adjust data for Lab16 on output
        if original_type != type_sig::LUT16 {
            return Some(lut);
        }
        // Here it is possible to get Lab on both sides
        if self.color_space() == ColorSpace::LAB {
            lut.insert_at_begin(Stage::alloc_lab_v4_to_v2())?;
        }
        if self.pcs() == ColorSpace::LAB {
            lut.insert_at_end(Stage::alloc_lab_v2_to_v4())?;
        }
        Some(lut)
    }

    /// `cmsIsMatrixShaper`: whether the profile is implemented as
    /// matrix-shaper.
    pub(crate) fn is_matrix_shaper(&self) -> bool {
        let tags: &[Signature] = match self.color_space() {
            ColorSpace::GRAY => &[tag::GRAY_TRC],
            ColorSpace::RGB => &[
                tag::RED_COLORANT,
                tag::GREEN_COLORANT,
                tag::BLUE_COLORANT,
                tag::RED_TRC,
                tag::GREEN_TRC,
                tag::BLUE_TRC,
            ],
            _ => return false,
        };
        tags.iter().all(|sig| self.is_tag(*sig))
    }

    /// `cmsIsIntentSupported` with `LCMS_USED_AS_INPUT`, `cmsIsCLUT`
    /// included.
    pub(crate) fn is_intent_supported(&self, intent: Intent) -> bool {
        let is_clut = if self.device_class() == ProfileClass::LINK {
            // For devicelinks, the supported intent is that one stated in the
            // header
            self.header_rendering_intent() == intent as u32
        } else {
            self.is_tag(device_to_pcs16(intent))
        };
        // Is there any matrix-shaper? If so, the intent is supported. This is
        // a bit odd, since V2 matrix shaper does not fully support relative
        // colorimetric because they cannot deal with non-zero black points,
        // but many profiles claims that, and this is certainly not true for V4
        // profiles.
        is_clut || self.is_matrix_shaper()
    }
}

/// `ChangeInterpolationToTrilinear`
fn change_interpolation_to_trilinear(lut: &mut Pipeline) {
    for stage in &mut lut.elements {
        if let StageData::Clut { params, .. } = &mut stage.data {
            params.trilinear = true;
        }
    }
}
