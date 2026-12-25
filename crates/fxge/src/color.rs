// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/cfx_color.cpp, cfx_color.h

//! `CFX_Color`: a colour of an annotation or a form field, as the numbers of
//! its `/C`, `/IC`, `/BC` or `/BG` array are: none, a gray, RGB or CMYK.

use std::ops::{Div, Sub};

use crate::dib::fx_dib::{Argb, ColorRef, argb_encode, fxargb_b, fxargb_g, fxargb_r};

/// `CFX_Color::Type`: ordered by increasing number of components, so that a
/// best colour type can be chosen during some conversions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum ColorType {
    /// `kTransparent`
    #[default]
    Transparent = 0,
    /// `kGray`
    Gray,
    /// `kRGB`
    Rgb,
    /// `kCMYK`
    Cmyk,
}

/// `CFX_Color::TypeAndARGB`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypeAndArgb {
    pub color_type: ColorType,
    pub argb: Argb,
}

impl TypeAndArgb {
    /// `TypeAndARGB::TypeAndARGB`
    pub const fn new(color_type: ColorType, argb: Argb) -> Self {
        Self { color_type, argb }
    }
}

/// `CFX_Color`. Two colours are equal when they are of the same type and
/// the components that the type has differ by less than 0.0001.
#[derive(Clone, Copy, Debug, Default)]
pub struct Color {
    /// `nColorType`
    pub color_type: ColorType,
    /// `fColor1`
    pub color1: f32,
    /// `fColor2`
    pub color2: f32,
    /// `fColor3`
    pub color3: f32,
    /// `fColor4`
    pub color4: f32,
}

/// `InRange`
fn in_range(comp: f32) -> bool {
    (0.0..=1.0).contains(&comp)
}

/// `ConvertCMYK2GRAY`
fn convert_cmyk2gray(c: f32, m: f32, y: f32, k: f32) -> Color {
    if !in_range(c) || !in_range(m) || !in_range(y) || !in_range(k) {
        return Color::make_gray(0.0);
    }
    Color::make_gray(1.0 - 1.0f32.min(0.3 * c + 0.59 * m + 0.11 * y + k))
}

/// `ConvertGRAY2CMYK`
fn convert_gray2cmyk(gray: f32) -> Color {
    if !in_range(gray) {
        return Color::make_cmyk(0.0, 0.0, 0.0, 0.0);
    }
    Color::make_cmyk(0.0, 0.0, 0.0, 1.0 - gray)
}

/// `ConvertGRAY2RGB`
fn convert_gray2rgb(gray: f32) -> Color {
    if !in_range(gray) {
        return Color::make_rgb(0.0, 0.0, 0.0);
    }
    Color::make_rgb(gray, gray, gray)
}

/// `ConvertRGB2GRAY`
fn convert_rgb2gray(r: f32, g: f32, b: f32) -> Color {
    if !in_range(r) || !in_range(g) || !in_range(b) {
        return Color::make_gray(0.0);
    }
    Color::make_gray(0.3 * r + 0.59 * g + 0.11 * b)
}

/// `ConvertCMYK2RGB`
fn convert_cmyk2rgb(c: f32, m: f32, y: f32, k: f32) -> Color {
    if !in_range(c) || !in_range(m) || !in_range(y) || !in_range(k) {
        return Color::make_rgb(0.0, 0.0, 0.0);
    }
    Color::make_rgb(
        1.0 - 1.0f32.min(c + k),
        1.0 - 1.0f32.min(m + k),
        1.0 - 1.0f32.min(y + k),
    )
}

/// `ConvertRGB2CMYK`
fn convert_rgb2cmyk(r: f32, g: f32, b: f32) -> Color {
    if !in_range(r) || !in_range(g) || !in_range(b) {
        return Color::make_cmyk(0.0, 0.0, 0.0, 0.0);
    }
    let c = 1.0 - r;
    let m = 1.0 - g;
    let y = 1.0 - b;
    Color::make_cmyk(c, m, y, c.min(m.min(y)))
}

impl Color {
    /// `CFX_Color::CFX_Color()`: the transparent colour.
    pub const fn new() -> Self {
        Self {
            color_type: ColorType::Transparent,
            color1: 0.0,
            color2: 0.0,
            color3: 0.0,
            color4: 0.0,
        }
    }

    /// `MakeTransparent`
    pub const fn make_transparent() -> Self {
        Self::new()
    }

    /// `MakeGray`
    pub const fn make_gray(g: f32) -> Self {
        Self {
            color_type: ColorType::Gray,
            color1: g,
            color2: 0.0,
            color3: 0.0,
            color4: 0.0,
        }
    }

    /// `MakeRGB`
    pub const fn make_rgb(r: f32, g: f32, b: f32) -> Self {
        Self {
            color_type: ColorType::Rgb,
            color1: r,
            color2: g,
            color3: b,
            color4: 0.0,
        }
    }

    /// `MakeCMYK`
    pub const fn make_cmyk(c: f32, m: f32, y: f32, k: f32) -> Self {
        Self {
            color_type: ColorType::Cmyk,
            color1: c,
            color2: m,
            color3: y,
            color4: k,
        }
    }

    /// `MakeRGBBytes`
    pub fn make_rgb_bytes(r: i32, g: i32, b: i32) -> Self {
        Self::make_rgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
    }

    /// `FromColorRef`. As in the original, the components are taken with
    /// `FXARGB_R`, `FXARGB_G` and `FXARGB_B`, so that the red of the result
    /// is what an `FX_COLORREF` has as its blue.
    pub fn from_color_ref(color_ref: ColorRef) -> Self {
        Self::make_rgb(
            f32::from(fxargb_r(color_ref)) / 255.0,
            f32::from(fxargb_g(color_ref)) / 255.0,
            f32::from(fxargb_b(color_ref)) / 255.0,
        )
    }

    /// `ConvertColorType`
    pub fn convert_color_type(&self, convert_color_type: ColorType) -> Color {
        if self.color_type == convert_color_type {
            return *self;
        }

        // What is converted to kTransparent is the default colour.
        match (self.color_type, convert_color_type) {
            (ColorType::Transparent, _) => {
                let mut ret = *self;
                ret.color_type = ColorType::Transparent;
                ret
            }
            (ColorType::Gray, ColorType::Rgb) => convert_gray2rgb(self.color1),
            (ColorType::Gray, ColorType::Cmyk) => convert_gray2cmyk(self.color1),
            (ColorType::Rgb, ColorType::Gray) => {
                convert_rgb2gray(self.color1, self.color2, self.color3)
            }
            (ColorType::Rgb, ColorType::Cmyk) => {
                convert_rgb2cmyk(self.color1, self.color2, self.color3)
            }
            (ColorType::Cmyk, ColorType::Gray) => {
                convert_cmyk2gray(self.color1, self.color2, self.color3, self.color4)
            }
            (ColorType::Cmyk, ColorType::Rgb) => {
                convert_cmyk2rgb(self.color1, self.color2, self.color3, self.color4)
            }
            _ => Color::new(),
        }
    }

    /// `ToFXColor`: the colour as an `FX_ARGB` word (the return type of the
    /// original says `FX_COLORREF`, but what it makes is `ArgbEncode`d), with
    /// `transparency` as its alpha. The transparent colour is 0.
    pub fn to_fx_color(&self, transparency: i32) -> ColorRef {
        let mut ret = match self.color_type {
            ColorType::Transparent => Color::make_transparent(),
            ColorType::Gray => convert_gray2rgb(self.color1),
            ColorType::Rgb => Color::make_rgb(self.color1, self.color2, self.color3),
            ColorType::Cmyk => convert_cmyk2rgb(self.color1, self.color2, self.color3, self.color4),
        };
        if self.color_type != ColorType::Transparent {
            ret.color4 = transparency as f32;
        }
        // The alpha goes from float to uint32_t (undefined in the original
        // when it is negative; 0 here), the others through int32_t, of
        // which the bits are taken.
        argb_encode(
            ret.color4 as u32,
            (ret.color1 * 255.0) as i32 as u32,
            (ret.color2 * 255.0) as i32 as u32,
            (ret.color3 * 255.0) as i32 as u32,
        )
    }
}

/// `CFX_Color::operator-`: only the components that the type has are
/// changed; the transparent colour becomes an RGB gray.
impl Sub<f32> for Color {
    type Output = Color;

    fn sub(self, color_sub: f32) -> Color {
        let mut ret = Color {
            color_type: self.color_type,
            ..Color::new()
        };
        match self.color_type {
            ColorType::Transparent => {
                ret.color_type = ColorType::Rgb;
                ret.color1 = (1.0 - color_sub).max(0.0);
                ret.color2 = (1.0 - color_sub).max(0.0);
                ret.color3 = (1.0 - color_sub).max(0.0);
            }
            ColorType::Gray => {
                ret.color1 = (self.color1 - color_sub).max(0.0);
            }
            ColorType::Rgb => {
                ret.color1 = (self.color1 - color_sub).max(0.0);
                ret.color2 = (self.color2 - color_sub).max(0.0);
                ret.color3 = (self.color3 - color_sub).max(0.0);
            }
            ColorType::Cmyk => {
                ret.color1 = (self.color1 - color_sub).max(0.0);
                ret.color2 = (self.color2 - color_sub).max(0.0);
                ret.color3 = (self.color3 - color_sub).max(0.0);
                ret.color4 = (self.color4 - color_sub).max(0.0);
            }
        }
        ret
    }
}

/// `CFX_Color::operator/`
impl Div<f32> for Color {
    type Output = Color;

    fn div(self, color_divide: f32) -> Color {
        let mut ret = Color {
            color_type: self.color_type,
            ..Color::new()
        };
        match self.color_type {
            ColorType::Transparent => {
                ret.color_type = ColorType::Rgb;
                ret.color1 = 1.0 / color_divide;
                ret.color2 = 1.0 / color_divide;
                ret.color3 = 1.0 / color_divide;
            }
            ColorType::Gray => {
                ret.color1 = self.color1 / color_divide;
            }
            ColorType::Rgb => {
                ret.color1 = self.color1 / color_divide;
                ret.color2 = self.color2 / color_divide;
                ret.color3 = self.color3 / color_divide;
            }
            ColorType::Cmyk => {
                ret.color1 = self.color1 / color_divide;
                ret.color2 = self.color2 / color_divide;
                ret.color3 = self.color3 / color_divide;
                ret.color4 = self.color4 / color_divide;
            }
        }
        ret
    }
}

/// `operator==(const CFX_Color&, const CFX_Color&)`
impl PartialEq for Color {
    fn eq(&self, other: &Color) -> bool {
        if self.color_type != other.color_type {
            return false;
        }

        let is_nearly = |f1: f32, f2: f32| f1 - f2 < 0.0001 && f1 - f2 > -0.0001;

        match self.color_type {
            ColorType::Transparent => true,
            ColorType::Gray => is_nearly(self.color1, other.color1),
            ColorType::Rgb => {
                is_nearly(self.color1, other.color1)
                    && is_nearly(self.color2, other.color2)
                    && is_nearly(self.color3, other.color3)
            }
            ColorType::Cmyk => {
                is_nearly(self.color1, other.color1)
                    && is_nearly(self.color2, other.color2)
                    && is_nearly(self.color3, other.color3)
                    && is_nearly(self.color4, other.color4)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `EXPECT_FLOAT_EQ`: equal within 4 units in the last place.
    #[track_caller]
    fn expect_float_eq(expected: f32, actual: f32) {
        fn biased(f: f32) -> u32 {
            let bits = f.to_bits();
            if bits & 0x8000_0000 != 0 {
                (!bits).wrapping_add(1)
            } else {
                bits | 0x8000_0000
            }
        }
        assert!(
            !expected.is_nan() && !actual.is_nan(),
            "{expected} vs {actual}"
        );
        let distance = biased(expected).abs_diff(biased(actual));
        assert!(distance <= 4, "expected {expected}, actual {actual}");
    }

    #[test]
    fn operator_minus_unused_components() {
        // Construct a Gray color. Unused components (2, 3, 4) should be 0.0f.
        let c1 = Color::make_gray(0.2);
        assert_eq!(c1.color_type, ColorType::Gray);
        expect_float_eq(c1.color1, 0.2);
        expect_float_eq(c1.color2, 0.0);
        expect_float_eq(c1.color3, 0.0);
        expect_float_eq(c1.color4, 0.0);

        // Subtract a negative value (effectively adding).
        // This should only affect the active component (fColor1).
        let c2 = c1 - (-0.5);
        assert_eq!(c2.color_type, ColorType::Gray);
        expect_float_eq(c2.color1, 0.7);
        // These failed before the fix because they became 0.5f.
        expect_float_eq(c2.color2, 0.0);
        expect_float_eq(c2.color3, 0.0);
        expect_float_eq(c2.color4, 0.0);

        // Construct a Gray color with the expected value directly.
        let c3 = Color::make_gray(0.7);

        // Should be equal.
        assert_eq!(c2, c3);

        // Construct a Gray color with non-zero unused components.
        let mut c4 = Color::make_gray(0.7);
        c4.color2 = 0.5;
        c4.color3 = 0.5;
        c4.color4 = 0.5;

        // Equality should ignore fColor2, fColor3, and fColor4.
        assert_eq!(c3, c4);
    }

    #[test]
    fn operator_slash_unused_components() {
        // Construct a Gray color. Unused components (2, 3, 4) should be 0.0f.
        let c1 = Color::make_gray(0.8);

        // Divide.
        let c2 = c1 / 2.0;
        assert_eq!(c2.color_type, ColorType::Gray);
        expect_float_eq(c2.color1, 0.4);
        expect_float_eq(c2.color2, 0.0);
        expect_float_eq(c2.color3, 0.0);
        expect_float_eq(c2.color4, 0.0);

        let c3 = Color::make_gray(0.4);
        assert_eq!(c2, c3);
    }

    #[test]
    fn convert_color_type() {
        // Transparent
        let trans = Color::new();
        assert_eq!(
            ColorType::Transparent,
            trans.convert_color_type(ColorType::Transparent).color_type
        );
        assert_eq!(
            ColorType::Transparent,
            trans.convert_color_type(ColorType::Gray).color_type
        );
        assert_eq!(
            ColorType::Transparent,
            trans.convert_color_type(ColorType::Rgb).color_type
        );
        assert_eq!(
            ColorType::Transparent,
            trans.convert_color_type(ColorType::Cmyk).color_type
        );

        // Gray
        let gray = Color::make_gray(0.6);
        assert_eq!(
            ColorType::Transparent,
            gray.convert_color_type(ColorType::Transparent).color_type
        );
        assert_eq!(gray, gray.convert_color_type(ColorType::Gray));
        let gray_to_rgb = gray.convert_color_type(ColorType::Rgb);
        assert_eq!(ColorType::Rgb, gray_to_rgb.color_type);
        expect_float_eq(0.6, gray_to_rgb.color1);
        expect_float_eq(0.6, gray_to_rgb.color2);
        expect_float_eq(0.6, gray_to_rgb.color3);
        let gray_to_cmyk = gray.convert_color_type(ColorType::Cmyk);
        assert_eq!(ColorType::Cmyk, gray_to_cmyk.color_type);
        expect_float_eq(0.0, gray_to_cmyk.color1);
        expect_float_eq(0.0, gray_to_cmyk.color2);
        expect_float_eq(0.0, gray_to_cmyk.color3);
        expect_float_eq(0.4, gray_to_cmyk.color4);

        // RGB
        let rgb = Color::make_rgb(0.2, 0.4, 0.6);
        assert_eq!(
            ColorType::Transparent,
            rgb.convert_color_type(ColorType::Transparent).color_type
        );
        assert_eq!(rgb, rgb.convert_color_type(ColorType::Rgb));
        let rgb_to_gray = rgb.convert_color_type(ColorType::Gray);
        assert_eq!(ColorType::Gray, rgb_to_gray.color_type);
        expect_float_eq(
            0.3f32 * 0.2f32 + 0.59f32 * 0.4f32 + 0.11f32 * 0.6f32,
            rgb_to_gray.color1,
        );
        let rgb_to_cmyk = rgb.convert_color_type(ColorType::Cmyk);
        assert_eq!(ColorType::Cmyk, rgb_to_cmyk.color_type);
        expect_float_eq(0.8, rgb_to_cmyk.color1);
        expect_float_eq(0.6, rgb_to_cmyk.color2);
        expect_float_eq(0.4, rgb_to_cmyk.color3);
        expect_float_eq(0.4, rgb_to_cmyk.color4);

        // CMYK
        let cmyk = Color::make_cmyk(0.1, 0.2, 0.3, 0.4);
        assert_eq!(
            ColorType::Transparent,
            cmyk.convert_color_type(ColorType::Transparent).color_type
        );
        assert_eq!(cmyk, cmyk.convert_color_type(ColorType::Cmyk));
        let cmyk_to_gray = cmyk.convert_color_type(ColorType::Gray);
        assert_eq!(ColorType::Gray, cmyk_to_gray.color_type);
        expect_float_eq(
            1.0f32 - (0.3f32 * 0.1f32 + 0.59f32 * 0.2f32 + 0.11f32 * 0.3f32 + 0.4f32),
            cmyk_to_gray.color1,
        );
        let cmyk_to_rgb = cmyk.convert_color_type(ColorType::Rgb);
        assert_eq!(ColorType::Rgb, cmyk_to_rgb.color_type);
        expect_float_eq(0.5, cmyk_to_rgb.color1);
        expect_float_eq(0.4, cmyk_to_rgb.color2);
        expect_float_eq(0.3, cmyk_to_rgb.color3);

        // Out-of-range inputs exercise fallback paths.
        let invalid_gray = Color::make_gray(-0.5);
        assert_eq!(
            Color::make_rgb(0.0, 0.0, 0.0),
            invalid_gray.convert_color_type(ColorType::Rgb)
        );
        assert_eq!(
            Color::make_cmyk(0.0, 0.0, 0.0, 0.0),
            invalid_gray.convert_color_type(ColorType::Cmyk)
        );

        let invalid_rgb = Color::make_rgb(2.0, 0.0, 0.0);
        assert_eq!(
            Color::make_gray(0.0),
            invalid_rgb.convert_color_type(ColorType::Gray)
        );
        assert_eq!(
            Color::make_cmyk(0.0, 0.0, 0.0, 0.0),
            invalid_rgb.convert_color_type(ColorType::Cmyk)
        );

        let invalid_cmyk = Color::make_cmyk(0.0, -1.0, 0.0, 0.0);
        assert_eq!(
            Color::make_gray(0.0),
            invalid_cmyk.convert_color_type(ColorType::Gray)
        );
        assert_eq!(
            Color::make_rgb(0.0, 0.0, 0.0),
            invalid_cmyk.convert_color_type(ColorType::Rgb)
        );
    }
}
