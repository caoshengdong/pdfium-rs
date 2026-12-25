// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_devicecs.cpp, cpdf_devicecs.h

//! `CPDF_DeviceCS`: DeviceGray, DeviceRGB and DeviceCMYK.
//!
//! A device colour space has nothing but its family, so there is no type
//! for it: these functions are what [`ColorSpace`] does for the three
//! families. The colour spaces themselves are the stock ones of
//! [`ColorSpace::get_stock_cs`].
//!
//! DeviceCMYK goes through `AdobeCmykToStandardRgb`, Adobe's table, which is
//! in `fxge`.

use fxcodec::fx_codec::reverse_rgb;

use crate::colorspace::{ColorSpace, Family, Kind};
use crate::fxge_standin::{RgbStruct, adobe_cmyk_to_standard_rgb, adobe_cmyk_to_standard_rgb_f};
use crate::util::clamp;

/// `NormalizeChannel`
fn normalize_channel(val: f32) -> f32 {
    clamp(val, 0.0, 1.0)
}

/// `CPDF_DeviceCS(Family family)`: `family` is one of the three device
/// families.
pub(crate) fn new_device_cs(family: Family) -> ColorSpace {
    debug_assert!(matches!(
        family,
        Family::DeviceGray | Family::DeviceRGB | Family::DeviceCMYK
    ));
    let mut cs = ColorSpace::new(family, Kind::Device);
    cs.set_components_for_stock_cs(ColorSpace::components_for_family(family));
    cs
}

/// `CPDF_DeviceCS::GetRGB`
pub(crate) fn get_rgb(family: Family, buf: &[f32]) -> Option<RgbStruct<f32>> {
    match family {
        Family::DeviceGray => {
            let pix = normalize_channel(*buf.first()?);
            Some(RgbStruct {
                red: pix,
                green: pix,
                blue: pix,
            })
        }
        Family::DeviceRGB => {
            let &[red, green, blue] = buf.first_chunk::<3>()?;
            Some(RgbStruct {
                red: normalize_channel(red),
                green: normalize_channel(green),
                blue: normalize_channel(blue),
            })
        }
        Family::DeviceCMYK => {
            let &[cyan, magenta, yellow, key] = buf.first_chunk::<4>()?;
            Some(adobe_cmyk_to_standard_rgb_f(
                normalize_channel(cyan),
                normalize_channel(magenta),
                normalize_channel(yellow),
                normalize_channel(key),
            ))
        }
        _ => None,
    }
}

/// `CPDF_DeviceCS::GetDefaultValue`
pub(crate) fn get_default_value(family: Family, component: i32) -> (f32, f32, f32) {
    // The initial DeviceCMYK color is "0 0 0 1", per ISO 32000-1:2008 8.6.8.
    if family == Family::DeviceCMYK && component == 3 {
        return (1.0, 0.0, 1.0);
    }

    // Every other device color space component, including the DeviceCMYK C, M
    // and Y components, has an initial value of 0, which is what
    // CPDF_ColorSpace::GetDefaultValue() sets `value` to.
    ColorSpace::default_default_value()
}

/// `CPDF_DeviceCS::TranslateImageLine`
pub(crate) fn translate_image_line(
    family: Family,
    dest: &mut [u8],
    src: &[u8],
    pixels: usize,
    is_transparency_mask: bool,
) {
    match family {
        Family::DeviceGray => {
            // Transparency masks are only used with CMYK colorspaces, not DeviceGray.
            debug_assert!(!is_transparency_mask);
            for (rgb_out, pix) in dest.as_chunks_mut::<3>().0.iter_mut().zip(src).take(pixels) {
                *rgb_out = [*pix; 3];
            }
        }
        Family::DeviceRGB => {
            // Transparency masks are only used with CMYK colorspaces, not DeviceRGB.
            debug_assert!(!is_transparency_mask);
            reverse_rgb(dest, src, pixels);
        }
        Family::DeviceCMYK => {
            let rgb_out = dest.as_chunks_mut::<3>().0.iter_mut();
            let cmyk_in = src.as_chunks::<4>().0;
            if is_transparency_mask {
                for (rgb_out, &[cyan, magenta, yellow, key]) in rgb_out.zip(cmyk_in).take(pixels) {
                    let k = 255 - i32::from(key);
                    rgb_out[0] = ((255 - i32::from(cyan)) * k / 255) as u8;
                    rgb_out[1] = ((255 - i32::from(magenta)) * k / 255) as u8;
                    rgb_out[2] = ((255 - i32::from(yellow)) * k / 255) as u8;
                }
                return;
            }
            for (rgb_out, &[cyan, magenta, yellow, key]) in rgb_out.zip(cmyk_in).take(pixels) {
                // TODO(tsepez): maybe this is a FX_BGR_STRUCT in reality?
                let rgb = adobe_cmyk_to_standard_rgb(cyan, magenta, yellow, key);
                rgb_out[0] = rgb.blue;
                rgb_out[1] = rgb.green;
                rgb_out[2] = rgb.red;
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/page/cpdf_devicecs_unittest.cpp
    // (Copyright 2017 The PDFium Authors), and tests of the image lines.

    use super::*;
    use crate::test_support::assert_float_eq;

    #[test]
    fn default_color() {
        let device_gray = new_device_cs(Family::DeviceGray);
        assert_eq!(device_gray.create_buf_and_set_default_color(), [0.0]);

        let device_rgb = new_device_cs(Family::DeviceRGB);
        assert_eq!(
            device_rgb.create_buf_and_set_default_color(),
            [0.0, 0.0, 0.0]
        );

        let device_cmyk = new_device_cs(Family::DeviceCMYK);
        assert_eq!(
            device_cmyk.create_buf_and_set_default_color(),
            [0.0, 0.0, 0.0, 1.0]
        );
    }

    #[test]
    fn get_rgb_from_gray() {
        let device_gray = new_device_cs(Family::DeviceGray);

        // Test normal values. For gray, only first value from buf should be used.
        let mut buf = [0.43, 0.11, 0.34];
        let rgb = device_gray.get_rgb(&buf).unwrap();
        assert_float_eq(0.43, rgb.red);
        assert_float_eq(0.43, rgb.green);
        assert_float_eq(0.43, rgb.blue);

        buf[0] = 0.872;
        let rgb = device_gray.get_rgb(&buf).unwrap();
        assert_float_eq(0.872, rgb.red);
        assert_float_eq(0.872, rgb.green);
        assert_float_eq(0.872, rgb.blue);

        // Test boundary values
        buf[0] = 0.0;
        let rgb = device_gray.get_rgb(&buf).unwrap();
        assert_float_eq(0.0, rgb.red);
        assert_float_eq(0.0, rgb.green);
        assert_float_eq(0.0, rgb.blue);

        buf[0] = 1.0;
        let rgb = device_gray.get_rgb(&buf).unwrap();
        assert_float_eq(1.0, rgb.red);
        assert_float_eq(1.0, rgb.green);
        assert_float_eq(1.0, rgb.blue);

        // Test out of range values
        buf[0] = -0.01;
        let rgb = device_gray.get_rgb(&buf).unwrap();
        assert_float_eq(0.0, rgb.red);
        assert_float_eq(0.0, rgb.green);
        assert_float_eq(0.0, rgb.blue);

        buf[0] = 12.5;
        let rgb = device_gray.get_rgb(&buf).unwrap();
        assert_float_eq(1.0, rgb.red);
        assert_float_eq(1.0, rgb.green);
        assert_float_eq(1.0, rgb.blue);
    }

    #[test]
    fn get_rgb_from_rgb() {
        let device_rgb = new_device_cs(Family::DeviceRGB);

        // Test normal values
        let mut buf = [0.13, 1.0, 0.652];
        let rgb = device_rgb.get_rgb(&buf).unwrap();
        assert_float_eq(0.13, rgb.red);
        assert_float_eq(1.0, rgb.green);
        assert_float_eq(0.652, rgb.blue);

        buf[0] = 0.0;
        buf[1] = 0.52;
        buf[2] = 0.78;
        let rgb = device_rgb.get_rgb(&buf).unwrap();
        assert_float_eq(0.0, rgb.red);
        assert_float_eq(0.52, rgb.green);
        assert_float_eq(0.78, rgb.blue);

        // Test out of range values
        buf[0] = -10.5;
        buf[1] = 100.0;
        let rgb = device_rgb.get_rgb(&buf).unwrap();
        assert_float_eq(0.0, rgb.red);
        assert_float_eq(1.0, rgb.green);
        assert_float_eq(0.78, rgb.blue);
    }

    #[test]
    fn get_rgb_from_cmyk() {
        let device_cmyk = new_device_cs(Family::DeviceCMYK);

        // Test normal values
        let mut buf = [0.6, 0.5, 0.3, 0.9];
        let rgb = device_cmyk.get_rgb(&buf).unwrap();
        assert_float_eq(0.0627451, rgb.red);
        assert_float_eq(0.0627451, rgb.green);
        assert_float_eq(0.10588236, rgb.blue);

        buf[0] = 0.15;
        buf[2] = 0.0;
        let rgb = device_cmyk.get_rgb(&buf).unwrap();
        assert_float_eq(0.2, rgb.red);
        assert_float_eq(0.0862745, rgb.green);
        assert_float_eq(0.16470589, rgb.blue);

        buf[2] = 1.0;
        buf[3] = 0.0;
        let rgb = device_cmyk.get_rgb(&buf).unwrap();
        assert_float_eq(0.85098046, rgb.red);
        assert_float_eq(0.552941, rgb.green);
        assert_float_eq(0.15686275, rgb.blue);

        // Test out of range values
        buf[2] = 1.5;
        buf[3] = -0.6;
        let rgb = device_cmyk.get_rgb(&buf).unwrap();
        assert_float_eq(0.85098046, rgb.red);
        assert_float_eq(0.552941, rgb.green);
        assert_float_eq(0.15686275, rgb.blue);
    }

    // The tests below are not PDFium's.

    /// What `get_rgb_from_cmyk` checks that does not depend on the table:
    /// the components are clamped before they are converted.
    #[test]
    fn get_rgb_from_cmyk_clamps() {
        let device_cmyk = new_device_cs(Family::DeviceCMYK);
        let in_range = device_cmyk.get_rgb(&[0.15, 0.5, 1.0, 0.0]).unwrap();
        let out_of_range = device_cmyk.get_rgb(&[0.15, 0.5, 1.5, -0.6]).unwrap();
        assert_eq!(in_range, out_of_range);
        // Whatever the conversion, it is of the rounded bytes.
        let bytes = adobe_cmyk_to_standard_rgb(38, 128, 255, 0);
        assert_eq!(in_range.red, f32::from(bytes.red) * (1.0 / 255.0));
        assert_eq!(in_range.green, f32::from(bytes.green) * (1.0 / 255.0));
        assert_eq!(in_range.blue, f32::from(bytes.blue) * (1.0 / 255.0));
    }

    #[test]
    fn too_few_components() {
        assert!(new_device_cs(Family::DeviceGray).get_rgb(&[]).is_none());
        assert!(
            new_device_cs(Family::DeviceRGB)
                .get_rgb(&[0.5, 0.5])
                .is_none()
        );
        assert!(
            new_device_cs(Family::DeviceCMYK)
                .get_rgb(&[0.5, 0.5, 0.5])
                .is_none()
        );
    }

    #[test]
    fn properties() {
        let gray = new_device_cs(Family::DeviceGray);
        let rgb = new_device_cs(Family::DeviceRGB);
        let cmyk = new_device_cs(Family::DeviceCMYK);
        assert_eq!(gray.component_count(), 1);
        assert_eq!(rgb.component_count(), 3);
        assert_eq!(cmyk.component_count(), 4);
        for cs in [&gray, &rgb, &cmyk] {
            assert!(cs.is_normal());
            assert!(!cs.is_special());
            assert!(cs.get_icc_profile().is_none());
            assert!(cs.as_pattern_cs().is_none());
            assert!(cs.as_indexed_cs().is_none());
        }
        assert_eq!(cmyk.get_default_value(0), (0.0, 0.0, 1.0));
        assert_eq!(cmyk.get_default_value(3), (1.0, 0.0, 1.0));
        assert_eq!(rgb.get_default_value(3), (0.0, 0.0, 1.0));
    }

    #[test]
    fn translate_image_line_gray() {
        let gray = new_device_cs(Family::DeviceGray);
        let mut dest = [0xbd; 10];
        gray.translate_image_line(&mut dest, &[0, 128, 255, 7], 3, false);
        assert_eq!(dest, [0, 0, 0, 128, 128, 128, 255, 255, 255, 0xbd]);
        // More pixels than there are: no panic.
        let mut dest = [0xbd; 4];
        gray.translate_image_line(&mut dest, &[9], 5, false);
        assert_eq!(dest, [9, 9, 9, 0xbd]);
    }

    #[test]
    fn translate_image_line_rgb() {
        let rgb = new_device_cs(Family::DeviceRGB);
        let mut dest = [0xbd; 7];
        rgb.translate_image_line(&mut dest, &[1, 2, 3, 4, 5, 6], 2, false);
        assert_eq!(dest, [3, 2, 1, 6, 5, 4, 0xbd]);
    }

    #[test]
    fn translate_image_line_cmyk_transparency_mask() {
        // This branch has its own arithmetic and does not use the table.
        let cmyk = new_device_cs(Family::DeviceCMYK);
        let mut dest = [0xbd; 7];
        cmyk.translate_image_line(&mut dest, &[0, 0, 0, 0, 255, 51, 0, 128], 2, true);
        // k = 127: (0 * 127) / 255, (204 * 127) / 255, (255 * 127) / 255.
        assert_eq!(dest, [255, 255, 255, 0, 101, 127, 0xbd]);
    }

    #[test]
    fn translate_image_line_cmyk_order() {
        // Blue comes first.
        let cmyk = new_device_cs(Family::DeviceCMYK);
        let mut dest = [0xbd; 3];
        cmyk.translate_image_line(&mut dest, &[255, 0, 0, 0], 1, false);
        let rgb = adobe_cmyk_to_standard_rgb(255, 0, 0, 0);
        assert_eq!(dest, [rgb.blue, rgb.green, rgb.red]);
    }
}
