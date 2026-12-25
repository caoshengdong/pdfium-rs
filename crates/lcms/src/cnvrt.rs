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
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmscnvrt.c

//! The default way to link profiles, as the ICC describes it.

use crate::io0::{ColorSpace, Profile, ProfileClass};
use crate::lut::{Pipeline, Stage};
use crate::mtrx::{Mat3, Vec3};
use crate::pcs::{CieXyz, D50_XYZ, MAX_ENCODEABLE_XYZ};
use crate::xform::Intent;

/// `ComputeBlackPointCompensation`: black point compensation, implemented as a
/// linear scaling in XYZ. Black points should come relative to the white
/// point.
///
/// This is a linear scaling in the form ax+b, where
/// a = (bpout - D50) / (bpin - D50)
/// b = - D50* (bpout - bpin) / (bpin - D50)
fn compute_black_point_compensation(
    black_point_in: &CieXyz,
    black_point_out: &CieXyz,
) -> (Mat3, Vec3) {
    let scaling = |bp_in: f64, bp_out: f64, d50: f64| {
        let t = bp_in - d50;
        ((bp_out - d50) / t, -d50 * (bp_out - bp_in) / t)
    };
    let (ax, bx) = scaling(black_point_in.x, black_point_out.x, D50_XYZ.x);
    let (ay, by) = scaling(black_point_in.y, black_point_out.y, D50_XYZ.y);
    let (az, bz) = scaling(black_point_in.z, black_point_out.z, D50_XYZ.z);
    let m = Mat3([[ax, 0.0, 0.0], [0.0, ay, 0.0], [0.0, 0.0, az]]);
    (m, [bx, by, bz])
}

/// `IsEmptyLayer`: just to see if m matrix should be applied.
fn is_empty_layer(m: &Mat3, off: &Vec3) -> bool {
    let mut diff = 0.0;
    for (a, b) in m.values().zip(Mat3::IDENTITY.values()) {
        diff += (a - b).abs();
    }
    for v in off {
        diff += v.abs();
    }
    diff < 0.002
}

/// `ComputeConversion`: the conversion layer between two profiles, for the
/// intents that are not absolute colorimetric.
fn compute_conversion(
    previous: &Profile,
    profile: &Profile,
    intent: Intent,
    bpc: bool,
) -> (Mat3, Vec3) {
    // m and off are set to identity and this is detected latter on
    let mut m = Mat3::IDENTITY;
    let mut off = [0.0; 3];
    if bpc {
        let black_point_in = previous.detect_black_point(intent);
        let black_point_out = profile.detect_black_point(intent);
        // If black points are equal, then do nothing
        if black_point_in != black_point_out {
            (m, off) = compute_black_point_compensation(&black_point_in, &black_point_out);
        }
    }

    // Offset should be adjusted because the encoding. We encode XYZ normalized
    // to 0..1.0, to do that, we divide by MAX_ENCODEABLE_XZY. The conversion
    // stage goes XYZ -> XYZ so we have first to convert from encoded to XYZ
    // and then convert back to encoded.
    // y = Mx + Off
    // x = x'c
    // y = M x'c + Off
    // y = y'c; y' = y / c
    // y' = (Mx'c + Off) /c = Mx' + (Off / c)
    (m, off.map(|v| v / MAX_ENCODEABLE_XYZ))
}

/// `AddConversion`: adds a conversion stage if needed. If a matrix/offset m is
/// given, it applies to XYZ space.
fn add_conversion(
    result: &mut Pipeline,
    in_pcs: ColorSpace,
    out_pcs: ColorSpace,
    (m, off): (Mat3, Vec3),
) -> Option<()> {
    let layer = (!is_empty_layer(&m, &off)).then(|| Stage::alloc_matrix3(&m, Some(off)));

    // Handle PCS mismatches. A specialized stage is added to the LUT in such
    // case
    let stages = match (in_pcs, out_pcs) {
        (ColorSpace::XYZ, ColorSpace::XYZ) => [None, layer, None],
        (ColorSpace::XYZ, ColorSpace::LAB) => [None, layer, Some(Stage::alloc_xyz_to_lab())],
        (ColorSpace::LAB, ColorSpace::XYZ) => [Some(Stage::alloc_lab_to_xyz()), layer, None],
        (ColorSpace::LAB, ColorSpace::LAB) => match layer {
            Some(_) => [
                Some(Stage::alloc_lab_to_xyz()),
                layer,
                Some(Stage::alloc_xyz_to_lab()),
            ],
            None => [None, None, None],
        },
        // On colorspaces other than PCS, check for same space
        (ColorSpace::XYZ | ColorSpace::LAB, _) => return None,
        _ if in_pcs != out_pcs => return None,
        _ => [None, None, None],
    };
    for stage in stages.into_iter().flatten() {
        result.insert_at_end(stage)?;
    }
    Some(())
}

/// `ColorSpaceIsCompatible`: is a given space compatible with another?
fn color_space_is_compatible(a: ColorSpace, b: ColorSpace) -> bool {
    const FOUR_COLOR: ColorSpace = ColorSpace(u32::from_be_bytes(*b"4CLR"));
    // If they are same, they are compatible.
    a == b
        // Check for MCH4 substitution of CMYK
        || matches!(
            (a, b),
            (FOUR_COLOR, ColorSpace::CMYK) | (ColorSpace::CMYK, FOUR_COLOR)
        )
        // Check for XYZ/Lab. Those spaces are interchangeable as they can be
        // computed one from other.
        || matches!(
            (a, b),
            (ColorSpace::XYZ, ColorSpace::LAB) | (ColorSpace::LAB, ColorSpace::XYZ)
        )
}

/// `_cmsLinkProfiles` and `DefaultICCintents`: chains two profiles into a
/// single pipeline.
pub(crate) fn link_profiles(profiles: [&Profile; 2], intent: Intent) -> Option<Pipeline> {
    // Allocate an empty LUT for holding the result. 0 as channel count means
    // 'undefined'
    let mut result = Pipeline::alloc(0, 0)?;
    let mut current_color_space = profiles[0].color_space();
    let mut previous: Option<&Profile> = None;
    for profile in profiles {
        // Check if black point is really needed or allowed. Note that
        // following Adobe's document: BPC does not apply to devicelink
        // profiles, nor to abs colorimetric, and applies always on V4
        // perceptual and saturation.
        let bpc =
            intent != Intent::RelativeColorimetric && profile.encoded_icc_version() >= 0x4000000;

        let class = profile.device_class();
        let is_device_link = class == ProfileClass::LINK || class == ProfileClass::ABSTRACT;

        // First profile is used as input unless devicelink or abstract. Else
        // use profile in the input direction if current space is not PCS
        let is_input = (previous.is_none() && !is_device_link)
            || (current_color_space != ColorSpace::XYZ && current_color_space != ColorSpace::LAB);
        let (color_space_in, color_space_out) = if is_input || is_device_link {
            (profile.color_space(), profile.pcs())
        } else {
            (profile.pcs(), profile.color_space())
        };
        if !color_space_is_compatible(color_space_in, current_color_space) {
            return None;
        }

        let lut = if is_device_link {
            // If devicelink is found, then no custom intent is allowed and we
            // can read the LUT to be applied. Settings don't apply here.
            let lut = profile.read_devicelink_lut(intent)?;
            // What about abstract profiles?
            let conversion = match previous {
                Some(previous) if class == ProfileClass::ABSTRACT => {
                    compute_conversion(previous, profile, intent, bpc)
                }
                _ => (Mat3::IDENTITY, [0.0; 3]),
            };
            add_conversion(&mut result, current_color_space, color_space_in, conversion)?;
            lut
        } else if is_input {
            // Input direction means non-pcs connection, so proceed like
            // devicelinks
            profile.read_input_lut(intent)?
        } else {
            // Output direction means PCS connection. Intent may apply here
            let lut = profile.read_output_lut()?;
            let conversion = match previous {
                Some(previous) => compute_conversion(previous, profile, intent, bpc),
                None => (Mat3::IDENTITY, [0.0; 3]),
            };
            add_conversion(&mut result, current_color_space, color_space_in, conversion)?;
            lut
        };

        // Concatenate to the output LUT
        result.cat(&lut)?;

        // Update current space
        current_color_space = color_space_out;
        previous = Some(profile);
    }
    Some(result)
}
