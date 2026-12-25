// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/icc/icc_transform.cpp, icc_transform.h

//! `IccTransform`: colours of an ICC profile to sRGB, by Little CMS.

use lcms::{ColorSpace, Intent, Profile, Transform, channels_of};

/// `IccTransform`: a transform from the colours of an ICC profile to sRGB.
#[derive(Debug)]
pub struct IccTransform {
    transform: Transform,
    src_components: usize,
    lab: bool,
    normal: bool,
}

/// `DecodeLab`: decodes 8-bit PDF Lab samples into CIE L*a*b* floats.
fn decode_lab([l, a, b]: [u8; 3]) -> [f32; 3] {
    [
        f32::from(u16::from(l) * 100) / 255.0,
        f32::from(i16::from(a) - 128),
        f32::from(i16::from(b) - 128),
    ]
}

impl IccTransform {
    /// `IccTransform::CreateTransformSRGB`: a transform from the colours of
    /// the ICC profile `span` to sRGB. `None` for a profile that is damaged or
    /// has a number of components that a PDF file cannot use.
    pub fn create_transform_srgb(span: &[u8]) -> Option<IccTransform> {
        let src_profile = Profile::open_from_mem(span)?;
        let dst_profile = Profile::create_srgb()?;

        let src_cs = src_profile.color_space();
        let components = channels_of(src_cs);
        if !Self::is_valid_icc_components(i32::try_from(components).ok()?) {
            return None;
        }
        let lab = src_cs == ColorSpace::LAB;
        let normal = [ColorSpace::GRAY, ColorSpace::RGB, ColorSpace::CMYK].contains(&src_cs);
        let transform = if lab {
            Transform::new_lab_float(&src_profile, &dst_profile, Intent::Perceptual)?
        } else {
            Transform::new(&src_profile, components, &dst_profile, Intent::Perceptual)?
        };
        Some(IccTransform {
            transform,
            src_components: components as usize,
            lab,
            normal,
        })
    }

    /// `IccTransform::Translate`: one colour, `components()` values, to the
    /// three of sRGB. Values that are missing count as zero.
    pub fn translate(&self, src_values: &[f32], dest_values: &mut [f32; 3]) {
        let mut output = [[0; 3]];
        if self.lab {
            let mut input = [0.0; 3];
            for (dst, src) in input.iter_mut().zip(src_values) {
                *dst = *src;
            }
            self.transform.do_transform_lab(&[input], &mut output);
        } else {
            // See `is_valid_icc_components`.
            let mut inputs = [0; 4];
            for (dst, src) in inputs.iter_mut().zip(src_values) {
                *dst = (src * 255.0).clamp(0.0, 255.0) as u8;
            }
            let inputs = inputs.get(..self.src_components).unwrap_or_default();
            self.transform
                .do_transform(inputs, output.as_flattened_mut());
        }
        let [[blue, green, red]] = output;
        *dest_values = [red, green, blue].map(|value| f32::from(value) / 255.0);
    }

    /// `IccTransform::TranslateScanline`: `pixels` pixels of `components()`
    /// bytes in `src` to pixels of three bytes, blue first, in `dest`. Stops
    /// where one of them ends.
    pub fn translate_scanline(&self, dest: &mut [u8], src: &[u8], pixels: i32) {
        let pixels = usize::try_from(pixels).unwrap_or(0);
        let (dest, _) = dest.as_chunks_mut::<3>();
        let count = pixels.min(dest.len());
        let dest = &mut dest[..count];
        if !self.lab {
            self.transform.do_transform(src, dest.as_flattened_mut());
            return;
        }

        // LittleCMS lacks an input format for 8-bit PDF Lab encoding.
        // `TYPE_LabV2_8` expects legacy ICC v2 integer encoding, which
        // distorts neutral gray (a*=0, b*=0) and scales L*=100 to 100.392.
        // Promote 8-bit PDF Lab samples to float inputs (`TYPE_Lab_FLT`) to
        // preserve accurate colors.
        let (src, _) = src.as_chunks::<3>();
        let mut inputs = [[0.0; 3]; 256];
        for (src, dest) in src.chunks(inputs.len()).zip(dest.chunks_mut(inputs.len())) {
            for (input, src) in inputs.iter_mut().zip(src) {
                *input = decode_lab(*src);
            }
            self.transform.do_transform_lab(&inputs[..src.len()], dest);
        }
    }

    /// `IccTransform::components`
    pub fn components(&self) -> usize {
        self.src_components
    }

    /// `IccTransform::IsNormal`: whether the colour space of the profile is
    /// gray, RGB or CMYK.
    pub fn is_normal(&self) -> bool {
        self.normal
    }

    /// `IccTransform::IsValidIccComponents`: whether a profile may have this
    /// number of components.
    pub fn is_valid_icc_components(components: i32) -> bool {
        // According to PDF spec, number of components must be 1, 3, or 4.
        components == 1 || components == 3 || components == 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the original tests make with Little CMS: `cmsCreate_sRGBProfile`,
    /// `cmsCreateLab4Profile` and `cmsCreateGrayProfile` with a gamma of 2.2,
    /// written with `cmsSaveProfileToMem`.
    const SRGB: &[u8] = include_bytes!("../tests/resources/icc/srgb.icc");
    const LAB4: &[u8] = include_bytes!("../tests/resources/icc/lab4.icc");
    const GRAY: &[u8] = include_bytes!("../tests/resources/icc/gray.icc");

    fn assert_near(values: [f32; 3], expected: [f32; 3]) {
        for (value, expected) in values.iter().zip(expected) {
            assert!((value - expected).abs() <= 0.05, "{values:?}");
        }
    }

    #[test]
    fn is_valid_icc_components() {
        for components in [1, 3, 4] {
            assert!(IccTransform::is_valid_icc_components(components));
        }
        for components in [-1, 0, 2, 5, 16] {
            assert!(!IccTransform::is_valid_icc_components(components));
        }
    }

    #[test]
    fn invalid_profiles() {
        assert!(IccTransform::create_transform_srgb(&[]).is_none());
        assert!(IccTransform::create_transform_srgb(&[0, 1, 2, 3, 4]).is_none());
        for profile in [SRGB, LAB4, GRAY] {
            for len in 0..profile.len() {
                let _ = IccTransform::create_transform_srgb(&profile[..len]);
            }
        }
    }

    #[test]
    fn srgb_profile() {
        let transform = IccTransform::create_transform_srgb(SRGB).unwrap();
        assert_eq!(transform.components(), 3);
        assert!(transform.is_normal());

        // Translate single pixel float components.
        let mut dst_rgb = [0.0; 3];
        transform.translate(&[1.0, 0.0, 0.0], &mut dst_rgb);
        assert_near(dst_rgb, [1.0, 0.0, 0.0]);

        // Translate scanline with 8-bit samples. Note that destination is
        // BGR_8 format per cmsCreateTransform.
        let mut dst_pixel = [0; 3];
        transform.translate_scanline(&mut dst_pixel, &[255, 0, 0], 1);
        assert_eq!(dst_pixel, [0, 0, 255]);
    }

    #[test]
    fn lab_profile() {
        let transform = IccTransform::create_transform_srgb(LAB4).unwrap();
        assert_eq!(transform.components(), 3);
        assert!(!transform.is_normal());

        // L*=100, a*=0, b*=0 is diffuse white.
        let mut dst_rgb = [0.0; 3];
        transform.translate(&[100.0, 0.0, 0.0], &mut dst_rgb);
        assert_near(dst_rgb, [1.0; 3]);

        // Translate scanline with 8-bit Lab samples. 1 pixel = 3 bytes (L=255,
        // a=128, b=128 is diffuse white).
        let mut dst_pixel = [0; 3];
        transform.translate_scanline(&mut dst_pixel, &[255, 128, 128], 1);
        assert_eq!(dst_pixel, [255; 3]);

        // Translate scanline with multiple 8-bit Lab samples (2 pixels), and
        // with more than are decoded at a time.
        for pixels in [2, 1000] {
            let mut dst_pixels = vec![0; pixels * 3];
            let src = [255, 128, 128].repeat(pixels);
            transform.translate_scanline(&mut dst_pixels, &src, pixels as i32);
            assert!(dst_pixels.iter().all(|v| *v == 255));
        }
    }

    #[test]
    fn gray_profile() {
        let transform = IccTransform::create_transform_srgb(GRAY).unwrap();
        assert_eq!(transform.components(), 1);
        assert!(transform.is_normal());
        let mut dst_rgb = [0.0; 3];
        transform.translate(&[1.0], &mut dst_rgb);
        assert_near(dst_rgb, [1.0; 3]);
    }

    /// Lengths that the original aborts on.
    #[test]
    fn lengths_that_do_not_fit() {
        for profile in [SRGB, LAB4, GRAY] {
            let transform = IccTransform::create_transform_srgb(profile).unwrap();
            let mut dst_rgb = [0.0; 3];
            transform.translate(&[], &mut dst_rgb);
            transform.translate(&[f32::NAN; 9], &mut dst_rgb);
            transform.translate(&[f32::INFINITY; 9], &mut dst_rgb);
            transform.translate_scanline(&mut [0; 7], &[1; 5], 100);
            transform.translate_scanline(&mut [], &[1; 5], 1);
            // Only as many pixels as asked for.
            let mut dest = [7; 9];
            transform.translate_scanline(&mut dest, &[255, 128, 128].repeat(3), -1);
            assert_eq!(dest, [7; 9]);
            transform.translate_scanline(&mut dest, &[255, 128, 128].repeat(3), 1);
            assert_eq!(dest[3..], [7; 6]);
        }
    }
}
