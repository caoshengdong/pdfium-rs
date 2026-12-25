// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/dib/fx_dib.h, fx_dib.cpp

//! Pixel formats, colour words and the small colour helpers everything else
//! in the graphics engine is written with.
//!
//! Left out: `kBgraPremul`, `PreMultiplyColor`, `UnPreMultiplyColor` and
//! `GetSkiaBlendMode`, which exist only in PDFium's Skia build.

/// `FXDIB_Format`: the layout of a pixel.
///
/// Encoding:
/// - Bits-per-pixel: value & 0xFF
/// - Is mask: value & 0x100
/// - Has alpha: value & 0x200
/// - Is premultiplied-alpha: value & 0x400
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum DibFormat {
    /// `kInvalid`
    #[default]
    Invalid = 0,
    /// `k1bppRgb`
    Rgb1bpp = 0x001,
    /// `k8bppRgb`
    Rgb8bpp = 0x008,
    /// `kBgr`
    Bgr = 0x018,
    /// `kBgrx`
    Bgrx = 0x020,
    /// `k1bppMask`
    Mask1bpp = 0x101,
    /// `k8bppMask`
    Mask8bpp = 0x108,
    /// `kBgra`
    Bgra = 0x220,
}

impl DibFormat {
    /// `GetBppFromFormat`: bits per pixel, not bytes.
    #[inline]
    pub const fn bpp(self) -> i32 {
        (self as u16 & 0xff) as i32
    }

    /// `GetCompsFromFormat`: bytes per pixel, assuming 8 bits per component.
    #[inline]
    pub const fn comps(self) -> i32 {
        ((self as u16 & 0xff) / 8) as i32
    }

    /// `GetIsMaskFromFormat`
    #[inline]
    pub const fn is_mask(self) -> bool {
        self as u16 & 0x100 != 0
    }

    /// `GetIsAlphaFromFormat`
    #[inline]
    pub const fn is_alpha(self) -> bool {
        self as u16 & 0x200 != 0
    }
}

/// `GetBppFromFormat`: bits per pixel, not bytes.
#[inline]
pub const fn get_bpp_from_format(format: DibFormat) -> i32 {
    format.bpp()
}

/// `GetCompsFromFormat`: bytes per pixel, assuming 8 bits per component.
#[inline]
pub const fn get_comps_from_format(format: DibFormat) -> i32 {
    format.comps()
}

/// `GetIsMaskFromFormat`
#[inline]
pub const fn get_is_mask_from_format(format: DibFormat) -> bool {
    format.is_mask()
}

/// `GetIsAlphaFromFormat`
#[inline]
pub const fn get_is_alpha_from_format(format: DibFormat) -> bool {
    format.is_alpha()
}

/// `FX_ARGB`: A in the high bits, B in the low bits.
pub type Argb = u32;
/// `FX_CMYK`: C in the high bits, K in the low bits.
pub type Cmyk = u32;
/// `FX_COLORREF`: like the win32 COLORREF, BGR, that is `0x00BBGGRR`.
///
/// While the non-existent alpha component should be 0, some code uses
/// `0xFFFFFFFF` as a sentinel for an error.
pub type ColorRef = u32;

/// `FX_RGB_STRUCT`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RgbStruct<T> {
    pub red: T,
    pub green: T,
    pub blue: T,
}

/// `FX_BGR_STRUCT`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BgrStruct<T> {
    pub blue: T,
    pub green: T,
    pub red: T,
}

/// `FX_ARGB_STRUCT`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ArgbStruct<T> {
    pub alpha: T,
    pub red: T,
    pub green: T,
    pub blue: T,
}

/// `FX_ABGR_STRUCT`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AbgrStruct<T> {
    pub alpha: T,
    pub blue: T,
    pub green: T,
    pub red: T,
}

/// `FX_RGBA_STRUCT`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RgbaStruct<T> {
    pub red: T,
    pub green: T,
    pub blue: T,
    pub alpha: T,
}

/// `FX_BGRA_STRUCT`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BgraStruct<T> {
    pub blue: T,
    pub green: T,
    pub red: T,
    pub alpha: T,
}

/// `FX_CMYK_STRUCT`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CmykStruct<T> {
    pub cyan: T,
    pub magenta: T,
    pub yellow: T,
    pub key: T,
}

/// `FX_LAB_STRUCT`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LabStruct<T> {
    pub lightness_star: T,
    pub a_star: T,
    pub b_star: T,
}

/// `DecodeLab`: decodes an 8-bit PDF/ICC Lab sample into CIE L*a*b* floats.
#[inline]
pub fn decode_lab(lab: LabStruct<u8>) -> LabStruct<f32> {
    LabStruct {
        lightness_star: (i32::from(lab.lightness_star) * 100) as f32 / 255.0,
        a_star: (i32::from(lab.a_star) - 128) as f32,
        b_star: (i32::from(lab.b_star) - 128) as f32,
    }
}

/// `FXDIB_ResampleOptions`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResampleOptions {
    /// `bInterpolateBilinear`
    pub interpolate_bilinear: bool,
    /// `bHalftone`
    pub halftone: bool,
    /// `bNoSmoothing`
    pub no_smoothing: bool,
    /// `bLossy`
    pub lossy: bool,
}

impl ResampleOptions {
    /// `FXDIB_ResampleOptions::FXDIB_ResampleOptions`
    pub const fn new() -> Self {
        Self {
            interpolate_bilinear: false,
            halftone: false,
            no_smoothing: false,
            lossy: false,
        }
    }

    /// `HasAnyOptions`
    pub const fn has_any_options(&self) -> bool {
        self.interpolate_bilinear || self.halftone || self.no_smoothing || self.lossy
    }
}

/// `BlendMode`: see ISO 32000-1:2008, tables 136 and 137. The values are in
/// the order of the specification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum BlendMode {
    #[default]
    Normal = 0,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    /// `BlendMode::kLast`
    pub const LAST: BlendMode = BlendMode::Luminosity;

    /// All the modes, in the order of the specification.
    pub const ALL: [BlendMode; 16] = [
        BlendMode::Normal,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::Darken,
        BlendMode::Lighten,
        BlendMode::ColorDodge,
        BlendMode::ColorBurn,
        BlendMode::HardLight,
        BlendMode::SoftLight,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
    ];

    /// True for the modes at or after `kHue`, which blend the three
    /// components together.
    #[inline]
    pub const fn is_non_separable(self) -> bool {
        self as u8 >= BlendMode::Hue as u8
    }
}

/// `FXSYS_BGR`
#[inline]
pub const fn fxsys_bgr(b: u8, g: u8, r: u8) -> u32 {
    ((b as u32) << 16) | ((g as u32) << 8) | r as u32
}

/// `FXSYS_GetRValue`
#[inline]
pub const fn fxsys_get_r_value(bgr: u32) -> u8 {
    (bgr & 0xff) as u8
}

/// `FXSYS_GetGValue`
#[inline]
pub const fn fxsys_get_g_value(bgr: u32) -> u8 {
    ((bgr >> 8) & 0xff) as u8
}

/// `FXSYS_GetBValue`
#[inline]
pub const fn fxsys_get_b_value(bgr: u32) -> u8 {
    ((bgr >> 16) & 0xff) as u8
}

/// `FXSYS_GetUnsignedAlpha`
#[inline]
pub fn fxsys_get_unsigned_alpha(alpha: f32) -> u32 {
    (alpha * 255.0 + 0.5) as u32
}

/// `ArgbToBGRAStruct`
#[inline]
pub const fn argb_to_bgra_struct(argb: Argb) -> BgraStruct<u8> {
    BgraStruct {
        blue: fxargb_b(argb),
        green: fxargb_g(argb),
        red: fxargb_r(argb),
        alpha: fxargb_a(argb),
    }
}

/// `ArgbToBGRStruct`: ignores alpha.
#[inline]
pub const fn argb_to_bgr_struct(argb: Argb) -> BgrStruct<u8> {
    BgrStruct {
        blue: fxargb_b(argb),
        green: fxargb_g(argb),
        red: fxargb_r(argb),
    }
}

/// `ArgbToAlphaAndColorRef`: returns (a, FX_COLORREF).
#[inline]
pub const fn argb_to_alpha_and_color_ref(argb: Argb) -> (u8, ColorRef) {
    (fxargb_a(argb), argb_to_color_ref(argb))
}

/// `ArgbToColorRef`
#[inline]
pub const fn argb_to_color_ref(argb: Argb) -> ColorRef {
    fxsys_bgr(fxargb_b(argb), fxargb_g(argb), fxargb_r(argb))
}

/// `AlphaAndColorRefToArgb`
#[inline]
pub const fn alpha_and_color_ref_to_argb(a: i32, colorref: ColorRef) -> Argb {
    argb_encode(
        a as u32,
        fxsys_get_r_value(colorref) as u32,
        fxsys_get_g_value(colorref) as u32,
        fxsys_get_b_value(colorref) as u32,
    )
}

/// `ArgbEncode`. As in the original, the components are not masked: one that
/// is over 255 runs into its neighbour, and what leaves the word is lost.
#[inline]
pub const fn argb_encode(a: u32, r: u32, g: u32, b: u32) -> Argb {
    (a << 24) | (r << 16) | (g << 8) | b
}

/// `CmykEncode`
#[inline]
pub const fn cmyk_encode(c: u32, m: u32, y: u32, k: u32) -> Cmyk {
    (c << 24) | (m << 16) | (y << 8) | k
}

/// `FXARGB_A`
#[inline]
pub const fn fxargb_a(argb: Argb) -> u8 {
    (argb >> 24) as u8
}

/// `FXARGB_R`
#[inline]
pub const fn fxargb_r(argb: Argb) -> u8 {
    (argb >> 16) as u8
}

/// `FXARGB_G`
#[inline]
pub const fn fxargb_g(argb: Argb) -> u8 {
    (argb >> 8) as u8
}

/// `FXARGB_B`
#[inline]
pub const fn fxargb_b(argb: Argb) -> u8 {
    argb as u8
}

/// `FXARGB_MUL_ALPHA`. The arithmetic is unsigned, as in the callers of the
/// macro, which pass an `FX_ARGB` and an alpha from 0 to 255.
#[inline]
pub const fn fxargb_mul_alpha(argb: Argb, alpha: u32) -> Argb {
    (((argb >> 24).wrapping_mul(alpha) / 255) << 24) | (argb & 0xffffff)
}

/// `FXRGB2GRAY`
#[inline]
pub const fn fxrgb2gray(r: i32, g: i32, b: i32) -> i32 {
    (b * 11 + g * 59 + r * 30) / 100
}

/// `AlphaMerge`
#[inline]
pub const fn alpha_merge(backdrop: i32, source: i32, source_alpha: i32) -> i32 {
    (backdrop * (255 - source_alpha) + source * source_alpha) / 255
}

/// `FXCMYK_TODIB`
#[inline]
pub const fn fxcmyk_todib(cmyk: Cmyk) -> u32 {
    ((cmyk >> 24) as u8 as u32)
        | (((cmyk >> 16) as u8 as u32) << 8)
        | (((cmyk >> 8) as u8 as u32) << 16)
        | ((cmyk as u8 as u32) << 24)
}

/// `FXARGB_TOBGRORDERDIB`
#[inline]
pub const fn fxargb_tobgrorderdib(argb: Argb) -> u32 {
    ((argb >> 16) as u8 as u32)
        | (((argb >> 8) as u8 as u32) << 8)
        | ((argb as u8 as u32) << 16)
        | (((argb >> 24) as u8 as u32) << 24)
}

/// `FXARGB_GetDIB`: reads the four bytes of a BGRA pixel. `p` must hold at
/// least four bytes; 0 if it does not.
#[inline]
pub fn fxargb_get_dib(p: &[u8]) -> Argb {
    match p {
        [b, g, r, a, ..] => argb_encode(u32::from(*a), u32::from(*r), u32::from(*g), u32::from(*b)),
        _ => 0,
    }
}

/// `FXARGB_SetDIB`: writes the four bytes of a BGRA pixel. `p` must hold at
/// least four bytes; nothing is written if it does not.
#[inline]
pub fn fxargb_set_dib(p: &mut [u8], argb: Argb) {
    if let [b, g, r, a, ..] = p {
        *b = fxargb_b(argb);
        *g = fxargb_g(argb);
        *r = fxargb_r(argb);
        *a = fxargb_a(argb);
    }
}

/// `ReverseCopy3Bytes`: `dest` and `src` must hold at least three bytes;
/// nothing is copied if one does not.
#[inline]
pub fn reverse_copy_3_bytes(dest: &mut [u8], src: &[u8]) {
    if let ([d0, d1, d2, ..], [s0, s1, s2, ..]) = (dest, src) {
        *d2 = *s0;
        *d1 = *s1;
        *d0 = *s2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argb_to_bgra_struct_test() {
        let white = argb_to_bgra_struct(0xffffffff);
        assert_eq!(0xff, white.blue);
        assert_eq!(0xff, white.green);
        assert_eq!(0xff, white.red);
        assert_eq!(0xff, white.alpha);

        let black = argb_to_bgra_struct(0xff000000);
        assert_eq!(0, black.blue);
        assert_eq!(0, black.green);
        assert_eq!(0, black.red);
        assert_eq!(0xff, black.alpha);

        let abeebead = argb_to_bgra_struct(0xabeebead);
        assert_eq!(0xad, abeebead.blue);
        assert_eq!(0xbe, abeebead.green);
        assert_eq!(0xee, abeebead.red);
        assert_eq!(0xab, abeebead.alpha);
    }

    #[test]
    fn alpha_merge_test() {
        assert_eq!(0, alpha_merge(0, 0, 0));
        assert_eq!(0, alpha_merge(0, 0, 127));
        assert_eq!(0, alpha_merge(0, 0, 255));
        assert_eq!(0, alpha_merge(0, 127, 0));
        assert_eq!(63, alpha_merge(0, 127, 127));
        assert_eq!(127, alpha_merge(0, 127, 255));
        assert_eq!(0, alpha_merge(0, 255, 0));
        assert_eq!(127, alpha_merge(0, 255, 127));
        assert_eq!(255, alpha_merge(0, 255, 255));
        assert_eq!(127, alpha_merge(127, 0, 0));
        assert_eq!(63, alpha_merge(127, 0, 127));
        assert_eq!(0, alpha_merge(127, 0, 255));
        assert_eq!(127, alpha_merge(127, 127, 0));
        assert_eq!(127, alpha_merge(127, 127, 127));
        assert_eq!(127, alpha_merge(127, 127, 255));
        assert_eq!(127, alpha_merge(127, 255, 0));
        assert_eq!(190, alpha_merge(127, 255, 127));
        assert_eq!(255, alpha_merge(127, 255, 255));
        assert_eq!(255, alpha_merge(255, 0, 0));
        assert_eq!(128, alpha_merge(255, 0, 127));
        assert_eq!(0, alpha_merge(255, 0, 255));
        assert_eq!(255, alpha_merge(255, 127, 0));
        assert_eq!(191, alpha_merge(255, 127, 127));
        assert_eq!(127, alpha_merge(255, 127, 255));
        assert_eq!(255, alpha_merge(255, 255, 0));
        assert_eq!(255, alpha_merge(255, 255, 127));
        assert_eq!(255, alpha_merge(255, 255, 255));
    }

    #[test]
    fn format_bits() {
        assert_eq!(1, DibFormat::Rgb1bpp.bpp());
        assert_eq!(32, DibFormat::Bgra.bpp());
        assert_eq!(3, DibFormat::Bgr.comps());
        assert!(DibFormat::Mask8bpp.is_mask());
        assert!(!DibFormat::Bgrx.is_alpha());
        assert!(DibFormat::Bgra.is_alpha());
    }

    #[test]
    fn colour_words() {
        assert_eq!(0x00332211, argb_to_color_ref(0x44112233));
        assert_eq!(0x44112233, alpha_and_color_ref_to_argb(0x44, 0x00332211));
        assert_eq!((0x44, 0x00332211), argb_to_alpha_and_color_ref(0x44112233));
        assert_eq!(0x33442211, fxargb_tobgrorderdib(0x33112244));
        assert_eq!(0x44332211, fxcmyk_todib(0x11223344));
        assert_eq!(0x22112233, fxargb_mul_alpha(0x44112233, 128));
        let mut p = [0u8; 4];
        fxargb_set_dib(&mut p, 0x44112233);
        assert_eq!([0x33, 0x22, 0x11, 0x44], p);
        assert_eq!(0x44112233, fxargb_get_dib(&p));
    }
}
