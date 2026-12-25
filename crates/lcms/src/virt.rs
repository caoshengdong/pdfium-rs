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
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmsvirt.c

//! Built-in profiles.

use std::rc::Rc;

use crate::gamma::ToneCurve;
use crate::io0::{ColorSpace, Profile, ProfileClass, TagObject, tag};
use crate::lut::{Pipeline, Stage};
use crate::pcs::{CieXyy, CieXyz};
use crate::types::type_sig;
use crate::wtpnt::build_rgb_to_xyz_transfer_matrix;

/// `Build_sRGBGamma`
fn build_srgb_gamma() -> Option<ToneCurve> {
    let parameters = [
        2.4,
        1. / 1.055,
        0.055 / 1.055,
        1. / 12.92,
        0.04045, // d
    ];
    ToneCurve::build_parametric(4, &parameters)
}

impl Profile {
    /// `cmsCreate_sRGBProfile`: a virtual profile of the sRGB space.
    ///
    /// Its tags hold the values as computed, not rounded to what a file could
    /// store. The descriptive ones, which nothing reads, are left out.
    pub fn create_srgb() -> Option<Profile> {
        const D65: CieXyy = CieXyy {
            x: 0.3127,
            y: 0.3290,
            yy: 1.0,
        };
        const REC709_PRIMARIES: [(f64, f64); 3] =
            [(0.6400, 0.3300), (0.3000, 0.6000), (0.1500, 0.0600)];
        let gamma = Rc::new(build_srgb_gamma()?);

        // `cmsCreateRGBProfileTHR`
        let m = build_rgb_to_xyz_transfer_matrix(&D65, &REC709_PRIMARIES)?.0;
        let colorant = |i: usize| {
            TagObject::Xyz(CieXyz {
                x: m[0][i],
                y: m[1][i],
                z: m[2][i],
            })
        };
        let curve = || TagObject::Curve(gamma.clone());
        Some(Profile::built_in(
            0x0440_0000,
            ProfileClass::DISPLAY,
            ColorSpace::RGB,
            ColorSpace::XYZ,
            vec![
                (tag::RED_COLORANT, type_sig::XYZ, colorant(0)),
                (tag::GREEN_COLORANT, type_sig::XYZ, colorant(1)),
                (tag::BLUE_COLORANT, type_sig::XYZ, colorant(2)),
                (tag::RED_TRC, type_sig::PARAMETRIC_CURVE, curve()),
                (tag::GREEN_TRC, type_sig::PARAMETRIC_CURVE, curve()),
                (tag::BLUE_TRC, type_sig::PARAMETRIC_CURVE, curve()),
            ],
        ))
    }

    /// `cmsCreateLab2Profile`: a virtual profile of the Lab space with the
    /// encoding of ICC version 2, for the white point D50. Its only table
    /// counts as one of the type `lut16`, as version 2 has it.
    pub(crate) fn create_lab2() -> Option<Profile> {
        let mut lut = Pipeline::alloc(3, 3)?;
        lut.insert_at_begin(Stage::alloc_identity_clut(3))?;
        Some(Profile::built_in(
            0x0210_0000,
            ProfileClass::ABSTRACT,
            ColorSpace::LAB,
            ColorSpace::LAB,
            vec![(
                tag::A_TO_B0,
                type_sig::LUT16,
                TagObject::Pipeline(Rc::new(lut)),
            )],
        ))
    }
}
