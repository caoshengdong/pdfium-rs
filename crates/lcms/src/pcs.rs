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
// Ported from Little CMS 2.19.1 as PDFium carries it: third_party/lcms/src/src/cmspcs.c

//! Conversions between XYZ and Lab, and what is known of each colour space.

use crate::io0::ColorSpace;

/// `cmsD50X`, `cmsD50Y`, `cmsD50Z`
pub(crate) const D50_XYZ: CieXyz = CieXyz {
    x: 0.9642,
    y: 1.0,
    z: 0.8249,
};

/// `MAX_ENCODEABLE_XYZ`
pub(crate) const MAX_ENCODEABLE_XYZ: f64 = 1.0 + 32767.0 / 32768.0;

/// `cmsCIEXYZ`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct CieXyz {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) z: f64,
}

/// `cmsCIExyY`
#[derive(Debug, Clone, Copy)]
pub(crate) struct CieXyy {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) yy: f64,
}

/// `cmsCIELab`
#[derive(Debug, Clone, Copy)]
pub(crate) struct CieLab {
    pub(crate) l: f64,
    pub(crate) a: f64,
    pub(crate) b: f64,
}

impl CieXyy {
    /// `cmsxyY2XYZ`
    pub(crate) fn to_xyz(self) -> CieXyz {
        CieXyz {
            x: (self.x / self.y) * self.yy,
            y: self.yy,
            z: ((1.0 - self.x - self.y) / self.y) * self.yy,
        }
    }
}

fn f(t: f64) -> f64 {
    const LIMIT: f64 = (24.0 / 116.0) * (24.0 / 116.0) * (24.0 / 116.0);
    if t <= LIMIT {
        (841.0 / 108.0) * t + (16.0 / 116.0)
    } else {
        t.powf(1.0 / 3.0)
    }
}

fn f_1(t: f64) -> f64 {
    const LIMIT: f64 = 24.0 / 116.0;
    if t <= LIMIT {
        return (108.0 / 841.0) * (t - (16.0 / 116.0));
    }
    t * t * t
}

/// `cmsXYZ2Lab`, for the white point D50.
pub(crate) fn xyz_to_lab(xyz: &CieXyz) -> CieLab {
    let fx = f(xyz.x / D50_XYZ.x);
    let fy = f(xyz.y / D50_XYZ.y);
    let fz = f(xyz.z / D50_XYZ.z);
    CieLab {
        l: 116.0 * fy - 16.0,
        a: 500.0 * (fx - fy),
        b: 200.0 * (fy - fz),
    }
}

/// `cmsLab2XYZ`, for the white point D50.
pub(crate) fn lab_to_xyz(lab: &CieLab) -> CieXyz {
    let y = (lab.l + 16.0) / 116.0;
    let x = y + 0.002 * lab.a;
    let z = y - 0.005 * lab.b;
    CieXyz {
        x: f_1(x) * D50_XYZ.x,
        y: f_1(y) * D50_XYZ.y,
        z: f_1(z) * D50_XYZ.z,
    }
}

/// `_cmsEndPointsBySpace`: the darkest colorant of the most common spaces, in
/// 16 bits.
pub(crate) fn black_by_space(space: ColorSpace) -> Option<&'static [u16]> {
    match space {
        ColorSpace::GRAY => Some(&[0]),
        ColorSpace::RGB => Some(&[0; 3]),
        // V4 Lab encoding.
        ColorSpace::LAB => Some(&[0, 0x8080, 0x8080]),
        // 400% of ink.
        ColorSpace::CMYK => Some(&[0xffff; 4]),
        ColorSpace::CMY => Some(&[0xffff; 3]),
        _ => None,
    }
}

/// The number in `MCHx` and `xCLR`, the generic colour spaces of 1 to 15
/// components.
fn generic_channels(space: ColorSpace) -> Option<u32> {
    let bytes = space.0.to_be_bytes();
    let digit = match bytes {
        [b'M', b'C', b'H', digit] | [digit, b'C', b'L', b'R'] => digit,
        _ => return None,
    };
    match digit {
        b'1'..=b'9' => Some(u32::from(digit - b'0')),
        b'A'..=b'F' => Some(u32::from(digit - b'A') + 10),
        _ => None,
    }
}

/// `_cmsLCMScolorSpace`: the `PT_` number of a colour space, 0 for an unknown
/// one.
pub(crate) fn lcms_color_space(space: ColorSpace) -> u32 {
    match space {
        ColorSpace::GRAY => 3,
        ColorSpace::RGB => 4,
        ColorSpace::CMY => 5,
        ColorSpace::CMYK => 6,
        ColorSpace::YCBCR => 7,
        ColorSpace::LUV => 8,
        ColorSpace::XYZ => 9,
        ColorSpace::LAB => 10,
        ColorSpace::LUVK => 11,
        ColorSpace::HSV => 12,
        ColorSpace::HLS => 13,
        ColorSpace::YXY => 14,
        _ => generic_channels(space).map_or(0, |n| 14 + n),
    }
}

/// `cmsChannelsOfColorSpace`; `None` for an unknown space.
pub(crate) fn channels_of_color_space(space: ColorSpace) -> Option<u32> {
    match space {
        ColorSpace::GRAY => Some(1),
        ColorSpace::XYZ
        | ColorSpace::LAB
        | ColorSpace::LUV
        | ColorSpace::YCBCR
        | ColorSpace::YXY
        | ColorSpace::RGB
        | ColorSpace::HSV
        | ColorSpace::HLS
        | ColorSpace::CMY => Some(3),
        ColorSpace::LUVK | ColorSpace::CMYK => Some(4),
        _ => generic_channels(space),
    }
}

/// `cmsChannelsOf`: the number of components of a colour space, three for one
/// that is not known.
pub fn channels_of(space: ColorSpace) -> u32 {
    channels_of_color_space(space).unwrap_or(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels() {
        assert_eq!(channels_of(ColorSpace::GRAY), 1);
        assert_eq!(channels_of(ColorSpace::LAB), 3);
        assert_eq!(channels_of(ColorSpace::CMYK), 4);
        assert_eq!(channels_of(ColorSpace(0x3243_4C52)), 2); // '2CLR'
        assert_eq!(channels_of(ColorSpace(0x4D43_4846)), 15); // 'MCHF'
        assert_eq!(channels_of(ColorSpace(0x4D43_4847)), 3); // 'MCHG'
        assert_eq!(channels_of_color_space(ColorSpace(0)), None);
        assert_eq!(lcms_color_space(ColorSpace(0x3143_4C52)), 15); // '1CLR'
    }

    #[test]
    fn lab_round_trip() {
        let lab = xyz_to_lab(&D50_XYZ);
        assert!((lab.l - 100.0).abs() < 1e-9 && lab.a.abs() < 1e-9 && lab.b.abs() < 1e-9);
        for (l, a, b) in [(0.0, 0.0, 0.0), (5.0, 3.0, -9.0), (60.0, -80.0, 70.0)] {
            let back = xyz_to_lab(&lab_to_xyz(&CieLab { l, a, b }));
            assert!((back.l - l).abs() < 1e-9);
            assert!((back.a - a).abs() < 1e-9);
            assert!((back.b - b).abs() < 1e-9);
        }
    }
}
