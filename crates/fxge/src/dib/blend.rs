// Copyright 2023 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/dib/blend.cpp, blend.h

//! The separable blend modes of ISO 32000-1:2008, 11.3.5.2, on one colour
//! component.
//!
//! The non-separable modes (hue, saturation, colour, luminosity) work on the
//! three components together; PDFium has them next to their only user, in
//! `cfx_scanlinecompositor.cpp`, and so has this port, in
//! [`scanline_compositor`](super::scanline_compositor).

use super::fx_dib::BlendMode;

/// `kColorSqrt`: what the lighter half of soft light takes in place of the
/// backdrop. It follows the curve of the specification's formula (a cubic for
/// dark backdrops, the square root above them) without being either rounding
/// of it, so it is PDFium's table, byte for byte.
const COLOR_SQRT: [u8; 256] = [
    0x00, 0x03, 0x07, 0x0b, 0x0f, 0x12, 0x16, 0x19, 0x1d, 0x20, 0x23, 0x26, 0x29, 0x2c, 0x2f, 0x32,
    0x35, 0x37, 0x3a, 0x3c, 0x3f, 0x41, 0x43, 0x46, 0x48, 0x4a, 0x4c, 0x4e, 0x50, 0x52, 0x54, 0x56,
    0x57, 0x59, 0x5b, 0x5c, 0x5e, 0x60, 0x61, 0x63, 0x64, 0x65, 0x67, 0x68, 0x69, 0x6b, 0x6c, 0x6d,
    0x6e, 0x70, 0x71, 0x72, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x7b, 0x7c, 0x7d, 0x7e,
    0x80, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x87, 0x88, 0x89, 0x8a, 0x8b, 0x8c, 0x8d, 0x8e,
    0x8f, 0x90, 0x91, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x97, 0x98, 0x99, 0x9a, 0x9b, 0x9c,
    0x9c, 0x9d, 0x9e, 0x9f, 0xa0, 0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa4, 0xa5, 0xa6, 0xa7, 0xa7, 0xa8,
    0xa9, 0xaa, 0xaa, 0xab, 0xac, 0xad, 0xad, 0xae, 0xaf, 0xb0, 0xb0, 0xb1, 0xb2, 0xb3, 0xb3, 0xb4,
    0xb5, 0xb5, 0xb6, 0xb7, 0xb7, 0xb8, 0xb9, 0xba, 0xba, 0xbb, 0xbc, 0xbc, 0xbd, 0xbe, 0xbe, 0xbf,
    0xc0, 0xc0, 0xc1, 0xc2, 0xc2, 0xc3, 0xc4, 0xc4, 0xc5, 0xc6, 0xc6, 0xc7, 0xc7, 0xc8, 0xc9, 0xc9,
    0xca, 0xcb, 0xcb, 0xcc, 0xcc, 0xcd, 0xce, 0xce, 0xcf, 0xd0, 0xd0, 0xd1, 0xd1, 0xd2, 0xd3, 0xd3,
    0xd4, 0xd4, 0xd5, 0xd6, 0xd6, 0xd7, 0xd7, 0xd8, 0xd9, 0xd9, 0xda, 0xda, 0xdb, 0xdc, 0xdc, 0xdd,
    0xdd, 0xde, 0xde, 0xdf, 0xe0, 0xe0, 0xe1, 0xe1, 0xe2, 0xe2, 0xe3, 0xe4, 0xe4, 0xe5, 0xe5, 0xe6,
    0xe6, 0xe7, 0xe7, 0xe8, 0xe9, 0xe9, 0xea, 0xea, 0xeb, 0xeb, 0xec, 0xec, 0xed, 0xed, 0xee, 0xee,
    0xef, 0xf0, 0xf0, 0xf1, 0xf1, 0xf2, 0xf2, 0xf3, 0xf3, 0xf4, 0xf4, 0xf5, 0xf5, 0xf6, 0xf6, 0xf7,
    0xf7, 0xf8, 0xf8, 0xf9, 0xf9, 0xfa, 0xfa, 0xfb, 0xfb, 0xfc, 0xfc, 0xfd, 0xfd, 0xfe, 0xfe, 0xff,
];

/// `fxge::Blend`: blends one component of the source over one of the
/// backdrop. Both are expected from 0 to 255, which the original asserts in
/// debug builds only, because this runs three times a pixel.
///
/// The integer arithmetic is the original's: every division truncates, and
/// soft light looks the backdrop up in a table.
///
/// Only the separable modes are handled. A non-separable mode is an error
/// of the caller, who has to take those to the three-component blend
/// instead (`NOTREACHED()` in the original); the source comes back for one.
/// Components outside 0 to 255, which the original asserts against in debug
/// builds, are taken as the nearest of the two.
pub fn blend(blend_mode: BlendMode, back_color: i32, src_color: i32) -> i32 {
    let back_color = back_color.clamp(0, 255);
    let src_color = src_color.clamp(0, 255);

    match blend_mode {
        BlendMode::Normal => src_color,
        BlendMode::Multiply => src_color * back_color / 255,
        BlendMode::Screen => src_color + back_color - src_color * back_color / 255,
        BlendMode::Overlay => blend(BlendMode::HardLight, src_color, back_color),
        BlendMode::Darken => src_color.min(back_color),
        BlendMode::Lighten => src_color.max(back_color),
        BlendMode::ColorDodge => {
            if src_color == 255 {
                return 255;
            }
            (back_color * 255 / (255 - src_color)).min(255)
        }
        BlendMode::ColorBurn => {
            if src_color == 0 {
                return 0;
            }
            255 - ((255 - back_color) * 255 / src_color).min(255)
        }
        BlendMode::HardLight => {
            if src_color < 128 {
                return (src_color * back_color * 2) / 255;
            }
            blend(BlendMode::Screen, back_color, 2 * src_color - 255)
        }
        BlendMode::SoftLight => {
            if src_color < 128 {
                return back_color
                    - (255 - 2 * src_color) * back_color * (255 - back_color) / 255 / 255;
            }
            // `static_cast<uint8_t>(back_color)`: the table is indexed with
            // the low byte.
            back_color
                + (2 * src_color - 255)
                    * (i32::from(COLOR_SQRT[usize::from(back_color as u8)]) - back_color)
                    / 255
        }
        BlendMode::Difference => (back_color - src_color).abs(),
        BlendMode::Exclusion => back_color + src_color - 2 * back_color * src_color / 255,
        BlendMode::Hue | BlendMode::Saturation | BlendMode::Color | BlendMode::Luminosity => {
            // This function does not handle non-separable blend modes.
            src_color
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_normal() {
        assert_eq!(0, blend(BlendMode::Normal, 0, 0));
        assert_eq!(0, blend(BlendMode::Normal, 99, 0));
        assert_eq!(0, blend(BlendMode::Normal, 255, 0));
        assert_eq!(99, blend(BlendMode::Normal, 0, 99));
        assert_eq!(99, blend(BlendMode::Normal, 99, 99));
        assert_eq!(99, blend(BlendMode::Normal, 255, 99));
        assert_eq!(255, blend(BlendMode::Normal, 0, 255));
        assert_eq!(255, blend(BlendMode::Normal, 99, 255));
        assert_eq!(255, blend(BlendMode::Normal, 255, 255));
    }

    #[test]
    fn blend_multiply() {
        assert_eq!(0, blend(BlendMode::Multiply, 0, 0));
        assert_eq!(0, blend(BlendMode::Multiply, 99, 0));
        assert_eq!(0, blend(BlendMode::Multiply, 255, 0));
        assert_eq!(0, blend(BlendMode::Multiply, 0, 99));
        assert_eq!(38, blend(BlendMode::Multiply, 99, 99));
        assert_eq!(99, blend(BlendMode::Multiply, 255, 99));
        assert_eq!(0, blend(BlendMode::Multiply, 0, 255));
        assert_eq!(99, blend(BlendMode::Multiply, 99, 255));
        assert_eq!(255, blend(BlendMode::Multiply, 255, 255));
    }

    #[test]
    fn blend_screen() {
        assert_eq!(0, blend(BlendMode::Screen, 0, 0));
        assert_eq!(99, blend(BlendMode::Screen, 99, 0));
        assert_eq!(255, blend(BlendMode::Screen, 255, 0));
        assert_eq!(99, blend(BlendMode::Screen, 0, 99));
        assert_eq!(160, blend(BlendMode::Screen, 99, 99));
        assert_eq!(255, blend(BlendMode::Screen, 255, 99));
        assert_eq!(255, blend(BlendMode::Screen, 0, 255));
        assert_eq!(255, blend(BlendMode::Screen, 99, 255));
        assert_eq!(255, blend(BlendMode::Screen, 255, 255));
    }

    #[test]
    fn blend_overlay() {
        assert_eq!(0, blend(BlendMode::Overlay, 0, 0));
        assert_eq!(0, blend(BlendMode::Overlay, 99, 0));
        assert_eq!(143, blend(BlendMode::Overlay, 199, 0));
        assert_eq!(255, blend(BlendMode::Overlay, 255, 0));
        assert_eq!(0, blend(BlendMode::Overlay, 0, 99));
        assert_eq!(76, blend(BlendMode::Overlay, 99, 99));
        assert_eq!(187, blend(BlendMode::Overlay, 199, 99));
        assert_eq!(255, blend(BlendMode::Overlay, 255, 99));
        assert_eq!(0, blend(BlendMode::Overlay, 0, 199));
        assert_eq!(154, blend(BlendMode::Overlay, 99, 199));
        assert_eq!(231, blend(BlendMode::Overlay, 199, 199));
        assert_eq!(255, blend(BlendMode::Overlay, 255, 199));
        assert_eq!(0, blend(BlendMode::Overlay, 0, 255));
        assert_eq!(198, blend(BlendMode::Overlay, 99, 255));
        assert_eq!(255, blend(BlendMode::Overlay, 199, 255));
        assert_eq!(255, blend(BlendMode::Overlay, 255, 255));
    }

    #[test]
    fn blend_darken() {
        assert_eq!(0, blend(BlendMode::Darken, 0, 0));
        assert_eq!(0, blend(BlendMode::Darken, 99, 0));
        assert_eq!(0, blend(BlendMode::Darken, 255, 0));
        assert_eq!(0, blend(BlendMode::Darken, 0, 99));
        assert_eq!(99, blend(BlendMode::Darken, 99, 99));
        assert_eq!(99, blend(BlendMode::Darken, 255, 99));
        assert_eq!(0, blend(BlendMode::Darken, 0, 255));
        assert_eq!(99, blend(BlendMode::Darken, 99, 255));
        assert_eq!(255, blend(BlendMode::Darken, 255, 255));
    }

    #[test]
    fn blend_lighten() {
        assert_eq!(0, blend(BlendMode::Lighten, 0, 0));
        assert_eq!(99, blend(BlendMode::Lighten, 99, 0));
        assert_eq!(255, blend(BlendMode::Lighten, 255, 0));
        assert_eq!(99, blend(BlendMode::Lighten, 0, 99));
        assert_eq!(99, blend(BlendMode::Lighten, 99, 99));
        assert_eq!(255, blend(BlendMode::Lighten, 255, 99));
        assert_eq!(255, blend(BlendMode::Lighten, 0, 255));
        assert_eq!(255, blend(BlendMode::Lighten, 99, 255));
        assert_eq!(255, blend(BlendMode::Lighten, 255, 255));
    }

    #[test]
    fn blend_color_dodge() {
        assert_eq!(0, blend(BlendMode::ColorDodge, 0, 0));
        assert_eq!(99, blend(BlendMode::ColorDodge, 99, 0));
        assert_eq!(255, blend(BlendMode::ColorDodge, 255, 0));
        assert_eq!(0, blend(BlendMode::ColorDodge, 0, 99));
        assert_eq!(161, blend(BlendMode::ColorDodge, 99, 99));
        assert_eq!(255, blend(BlendMode::ColorDodge, 255, 99));
        assert_eq!(255, blend(BlendMode::ColorDodge, 0, 255));
        assert_eq!(255, blend(BlendMode::ColorDodge, 99, 255));
        assert_eq!(255, blend(BlendMode::ColorDodge, 255, 255));
    }

    #[test]
    fn blend_color_burn() {
        assert_eq!(0, blend(BlendMode::ColorBurn, 0, 0));
        assert_eq!(0, blend(BlendMode::ColorBurn, 99, 0));
        assert_eq!(0, blend(BlendMode::ColorBurn, 255, 0));
        assert_eq!(0, blend(BlendMode::ColorBurn, 0, 99));
        assert_eq!(0, blend(BlendMode::ColorBurn, 99, 99));
        assert_eq!(255, blend(BlendMode::ColorBurn, 255, 99));
        assert_eq!(0, blend(BlendMode::ColorBurn, 0, 255));
        assert_eq!(99, blend(BlendMode::ColorBurn, 99, 255));
        assert_eq!(255, blend(BlendMode::ColorBurn, 255, 255));
    }

    #[test]
    fn blend_hard_light() {
        assert_eq!(0, blend(BlendMode::HardLight, 0, 0));
        assert_eq!(0, blend(BlendMode::HardLight, 99, 0));
        assert_eq!(0, blend(BlendMode::HardLight, 255, 0));
        assert_eq!(0, blend(BlendMode::HardLight, 0, 99));
        assert_eq!(76, blend(BlendMode::HardLight, 99, 99));
        assert_eq!(198, blend(BlendMode::HardLight, 255, 99));
        assert_eq!(143, blend(BlendMode::HardLight, 0, 199));
        assert_eq!(187, blend(BlendMode::HardLight, 99, 199));
        assert_eq!(255, blend(BlendMode::HardLight, 255, 199));
        assert_eq!(255, blend(BlendMode::HardLight, 0, 255));
        assert_eq!(255, blend(BlendMode::HardLight, 99, 255));
        assert_eq!(255, blend(BlendMode::HardLight, 255, 255));
    }

    #[test]
    fn blend_soft_light() {
        assert_eq!(0, blend(BlendMode::SoftLight, 0, 0));
        assert_eq!(39, blend(BlendMode::SoftLight, 99, 0));
        assert_eq!(255, blend(BlendMode::SoftLight, 255, 0));
        assert_eq!(0, blend(BlendMode::SoftLight, 0, 99));
        assert_eq!(86, blend(BlendMode::SoftLight, 99, 99));
        assert_eq!(255, blend(BlendMode::SoftLight, 255, 99));
        assert_eq!(0, blend(BlendMode::SoftLight, 0, 199));
        assert_eq!(81, blend(BlendMode::SoftLight, 47, 199));
        assert_eq!(132, blend(BlendMode::SoftLight, 99, 199));
        assert_eq!(255, blend(BlendMode::SoftLight, 255, 199));
        assert_eq!(0, blend(BlendMode::SoftLight, 0, 255));
        assert_eq!(109, blend(BlendMode::SoftLight, 47, 255));
        assert_eq!(159, blend(BlendMode::SoftLight, 99, 255));
        assert_eq!(255, blend(BlendMode::SoftLight, 255, 255));
    }

    #[test]
    fn blend_difference() {
        assert_eq!(0, blend(BlendMode::Difference, 0, 0));
        assert_eq!(99, blend(BlendMode::Difference, 99, 0));
        assert_eq!(255, blend(BlendMode::Difference, 255, 0));
        assert_eq!(99, blend(BlendMode::Difference, 0, 99));
        assert_eq!(0, blend(BlendMode::Difference, 99, 99));
        assert_eq!(156, blend(BlendMode::Difference, 255, 99));
        assert_eq!(255, blend(BlendMode::Difference, 0, 255));
        assert_eq!(156, blend(BlendMode::Difference, 99, 255));
        assert_eq!(0, blend(BlendMode::Difference, 255, 255));
    }

    #[test]
    fn blend_exclusion() {
        assert_eq!(0, blend(BlendMode::Exclusion, 0, 0));
        assert_eq!(99, blend(BlendMode::Exclusion, 99, 0));
        assert_eq!(255, blend(BlendMode::Exclusion, 255, 0));
        assert_eq!(99, blend(BlendMode::Exclusion, 0, 99));
        assert_eq!(122, blend(BlendMode::Exclusion, 99, 99));
        assert_eq!(156, blend(BlendMode::Exclusion, 255, 99));
        assert_eq!(255, blend(BlendMode::Exclusion, 0, 255));
        assert_eq!(156, blend(BlendMode::Exclusion, 99, 255));
        assert_eq!(0, blend(BlendMode::Exclusion, 255, 255));
    }
}
