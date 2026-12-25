// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/cfx_substfont.cpp, cfx_substfont.h

//! How to change a font so that it looks like the one it stands for.

use fxcrt::ByteString;
use fxcrt::codepage::Charset;

use crate::font_util::{FONT_WEIGHT_BOLD, FONT_WEIGHT_NORMAL};

const WEIGHT_POW_ARRAY_SIZE: usize = 100;

const WEIGHT_POW: [u8; WEIGHT_POW_ARRAY_SIZE] = [
    0, 6, 12, 14, 16, 18, 22, 24, 28, 30, 32, 34, 36, 38, 40, 42, 44, 46, 48, 50, 52, 54, 56, 58,
    60, 62, 64, 66, 68, 70, 70, 72, 72, 74, 74, 74, 76, 76, 76, 78, 78, 78, 80, 80, 80, 82, 82, 82,
    84, 84, 84, 84, 86, 86, 86, 88, 88, 88, 88, 90, 90, 90, 90, 92, 92, 92, 92, 94, 94, 94, 94, 96,
    96, 96, 96, 96, 98, 98, 98, 98, 100, 100, 100, 100, 100, 102, 102, 102, 102, 102, 104, 104,
    104, 104, 104, 106, 106, 106, 106, 106,
];

const WEIGHT_POW_11: [u8; WEIGHT_POW_ARRAY_SIZE] = [
    0, 4, 7, 8, 9, 10, 12, 13, 15, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 28, 29, 30, 31, 32, 33,
    34, 35, 36, 37, 39, 39, 40, 40, 41, 41, 41, 42, 42, 42, 43, 43, 43, 44, 44, 44, 45, 45, 45, 46,
    46, 46, 46, 43, 47, 47, 48, 48, 48, 48, 45, 50, 50, 50, 46, 51, 51, 51, 52, 52, 52, 52, 53, 53,
    53, 53, 53, 54, 54, 54, 54, 55, 55, 55, 55, 55, 56, 56, 56, 56, 56, 57, 57, 57, 57, 57, 58, 58,
    58, 58, 58,
];

const WEIGHT_POW_SHIFT_JIS: [u8; WEIGHT_POW_ARRAY_SIZE] = [
    0, 0, 2, 4, 6, 8, 10, 14, 16, 20, 22, 26, 28, 32, 34, 38, 42, 44, 48, 52, 56, 60, 64, 66, 70,
    74, 78, 82, 86, 90, 96, 96, 96, 96, 98, 98, 98, 100, 100, 100, 100, 102, 102, 102, 102, 104,
    104, 104, 104, 104, 106, 106, 106, 106, 106, 108, 108, 108, 108, 108, 110, 110, 110, 110, 110,
    112, 112, 112, 112, 112, 112, 114, 114, 114, 114, 114, 114, 114, 116, 116, 116, 116, 116, 116,
    116, 118, 118, 118, 118, 118, 118, 118, 120, 120, 120, 120, 120, 120, 120, 120,
];

const ANGLE_SKEW: [i8; 30] = [
    0, -2, -3, -5, -7, -9, -11, -12, -14, -16, -18, -19, -21, -23, -25, -27, -29, -31, -32, -34,
    -36, -38, -40, -42, -45, -47, -49, -51, -53, -55,
];

fn get_skew_from_angle(angle: i32) -> i32 {
    // `angle` is non-positive so `-angle` is used as the index.
    angle
        .checked_neg()
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| ANGLE_SKEW.get(index))
        .map_or(-58, |&skew| i32::from(skew))
}

/// `CFX_SubstFont`: represents variations to apply on top of an existing
/// font/face to convert it to render as if it were an alternative font.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubstFont {
    family: ByteString,
    charset: Charset,
    weight: i32,
    italic_angle: i32,
    weight_cjk: i32,
    subst_cjk: bool,
    italic_cjk: bool,
    flag_mm: bool,
}

impl Default for SubstFont {
    fn default() -> Self {
        Self {
            family: ByteString::new(),
            charset: Charset::Ansi,
            weight: 0,
            italic_angle: 0,
            weight_cjk: 0,
            subst_cjk: false,
            italic_cjk: false,
            flag_mm: false,
        }
    }
}

impl SubstFont {
    /// `CFX_SubstFont()`
    pub fn new() -> Self {
        Self::default()
    }

    /// `UseChromeSerif`
    pub fn use_chrome_serif(&mut self) {
        self.weight = self.weight.wrapping_mul(4) / 5;
        self.family = ByteString::from("Chrome Serif");
    }

    /// `IsActualFontLoaded`
    ///
    /// The following is not a perfect solution and can be further improved.
    /// For example, if `self` is "Book" and the `base_font_name` is
    /// "Bookman", this function will return "true" even though the actual
    /// font "Bookman" is not loaded.
    /// An exact string match is not possible here, because the name of the
    /// substitute will be the same value for different postscript names.
    /// For example: "Times New Roman" for all of these `base_font_name`
    /// values: "TimesNewRoman,Bold", "TimesNewRomanPS-Bold",
    /// "TimesNewRomanBold" and "TimesNewRoman-Bold".
    pub fn is_actual_font_loaded(&self, base_font_name: &ByteString) -> bool {
        // Skip if we loaded the actual font.
        // example: TimesNewRoman,Bold -> Times New Roman
        let mut subst_font_name = self.family.clone();
        subst_font_name.remove(b' ');
        subst_font_name.make_lower();

        base_font_name.find(&subst_font_name) == Some(0)
    }

    /// `GetEffectiveSkew`: the font skew angle based on whether the font is
    /// a CID font.
    pub fn get_effective_skew(&self, is_cid_font: bool) -> i32 {
        if self.subst_cjk && is_cid_font {
            self.get_skew_cjk()
        } else {
            self.get_skew()
        }
    }

    /// `GetEffectiveWeight`: the font weight based on whether the font is a
    /// CID font.
    pub fn get_effective_weight(&self, is_cid_font: bool) -> i32 {
        if self.subst_cjk && is_cid_font {
            self.weight_cjk
        } else {
            self.weight
        }
    }

    /// `GetEmboldenLevelForRender`: the emboldening level for rendering, or
    /// `None`, for which the original has a negative level, on failure.
    pub fn get_embolden_level_for_render(
        &self,
        is_cid_font: bool,
        ft_matrix_xx: i32,
        ft_matrix_xy: i32,
    ) -> Option<i32> {
        if self.flag_mm {
            return Some(0);
        }
        let weight = self.get_effective_weight(is_cid_font);
        if weight <= 400 {
            return Some(0);
        }
        let level = i64::from(self.get_weight_level(((weight - 400) / 10) as usize)?);
        let level = level * (i64::from(ft_matrix_xx).abs() + i64::from(ft_matrix_xy).abs()) / 36655;
        Some(i32::try_from(level).unwrap_or(0))
    }

    /// `GetEmboldenLevelForLoad`: the emboldening level for path loading.
    pub fn get_embolden_level_for_load(&self) -> i32 {
        if self.flag_mm {
            return 0;
        }
        let weight = self.get_weight();
        if weight <= 400 {
            return 0;
        }
        self.get_weight_level_for_load(((weight - 400) / 10) as usize)
    }

    /// `GetEstimatedStemV`: the estimated stem width.
    pub fn get_estimated_stem_v(&self) -> i32 {
        self.weight / 5
    }

    /// `GetFamily`
    pub fn get_family(&self) -> &ByteString {
        &self.family
    }

    /// `GetSkew`
    pub fn get_skew(&self) -> i32 {
        get_skew_from_angle(self.italic_angle)
    }

    /// `GetWeight`
    pub fn get_weight(&self) -> i32 {
        self.weight
    }

    /// `GetItalicAngle`
    pub fn get_italic_angle(&self) -> i32 {
        self.italic_angle
    }

    /// `GetCharset`
    pub fn get_charset(&self) -> Charset {
        self.charset
    }

    /// `IsSymbolic`
    pub fn is_symbolic(&self) -> bool {
        self.charset == Charset::Symbol
    }

    /// `IsBold`
    pub fn is_bold(&self) -> bool {
        self.weight == FONT_WEIGHT_BOLD
    }

    /// `SetFamily`
    pub fn set_family(&mut self, family: impl Into<ByteString>) {
        self.family = family.into();
    }

    /// `SetCharset`
    pub fn set_charset(&mut self, charset: Charset) {
        self.charset = charset;
    }

    /// `SetWeight`
    pub fn set_weight(&mut self, weight: i32) {
        self.weight = weight;
    }

    /// `SetItalicAngle`
    pub fn set_italic_angle(&mut self, angle: i32) {
        self.italic_angle = angle;
    }

    /// `SetWeightCJK`
    pub fn set_weight_cjk(&mut self, weight: i32) {
        self.weight_cjk = weight;
    }

    /// `SetSubstCJK`
    pub fn set_subst_cjk(&mut self, subst: bool) {
        self.subst_cjk = subst;
    }

    /// `SetItalicCJK`
    pub fn set_italic_cjk(&mut self, italic: bool) {
        self.italic_cjk = italic;
    }

    /// `ConfigureExternalSubst`
    #[allow(clippy::too_many_arguments)]
    pub fn configure_external_subst(
        &mut self,
        face_name: &ByteString,
        charset: Charset,
        weight: i32,
        is_italic: bool,
        mut italic_angle: i32,
        face_is_bold: bool,
        face_is_italic: bool,
    ) {
        self.family = face_name.clone();
        self.charset = charset;
        let face_weight = if face_is_bold {
            FONT_WEIGHT_BOLD
        } else {
            FONT_WEIGHT_NORMAL
        };
        if weight != face_weight {
            self.weight = weight;
        }
        if is_italic && !face_is_italic {
            if italic_angle == 0 {
                italic_angle = -12;
            } else if italic_angle.unsigned_abs() < 5 {
                italic_angle = 0;
            }
            self.italic_angle = italic_angle;
        }
    }

    /// `SetIsBuiltInGenericFont`
    pub fn set_is_built_in_generic_font(&mut self) {
        self.flag_mm = true;
    }

    /// `IsBuiltInGenericFont`
    pub fn is_built_in_generic_font(&self) -> bool {
        self.flag_mm
    }

    fn get_weight_level(&self, index: usize) -> Option<u8> {
        if self.charset == Charset::ShiftJis {
            WEIGHT_POW_SHIFT_JIS.get(index).copied()
        } else {
            WEIGHT_POW_11.get(index).copied()
        }
    }

    /// Clamps index to size of table.
    fn get_weight_level_for_load(&self, index: usize) -> i32 {
        let index = index.min(WEIGHT_POW_ARRAY_SIZE - 1);
        if self.charset == Charset::ShiftJis {
            i32::from(WEIGHT_POW_SHIFT_JIS[index]) * 65536 / 36655
        } else {
            i32::from(WEIGHT_POW[index])
        }
    }

    fn get_skew_cjk(&self) -> i32 {
        get_skew_from_angle(if self.italic_cjk { -15 } else { 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_skew() {
        let mut font = SubstFont::new();
        font.set_italic_angle(-12);
        assert_eq!(-21, font.get_effective_skew(false));

        font.set_subst_cjk(true);
        font.set_italic_cjk(true);
        assert_eq!(-27, font.get_effective_skew(true));
    }

    #[test]
    fn effective_weight() {
        let mut font = SubstFont::new();
        font.set_weight(400);
        font.set_weight_cjk(700);
        font.set_subst_cjk(true);

        assert_eq!(400, font.get_effective_weight(false));
        assert_eq!(700, font.get_effective_weight(true));
    }

    #[test]
    fn embolden_levels() {
        let mut font = SubstFont::new();
        font.set_weight(700); // index = (700-400)/10 = 30

        assert_eq!(Some(1), font.get_embolden_level_for_render(false, 1024, 0));
        assert_eq!(70, font.get_embolden_level_for_load());

        // Test intermediate overflow handling (should not overflow final
        // result).
        // 39 * (30000000 + 30000000) = 2,340,000,000 > INT_MAX (2,147,483,647)
        // 2,340,000,000 / 36655 = 63838
        assert_eq!(
            Some(63838),
            font.get_embolden_level_for_render(false, 30000000, 30000000)
        );

        font.set_is_built_in_generic_font();
        assert_eq!(Some(0), font.get_embolden_level_for_render(false, 1024, 0));
        assert_eq!(0, font.get_embolden_level_for_load());
    }

    #[test]
    fn embolden_levels_of_extreme_weights() {
        let mut font = SubstFont::new();
        font.set_weight(1400);
        assert_eq!(None, font.get_embolden_level_for_render(false, 1024, 0));
        assert_eq!(106, font.get_embolden_level_for_load());
        font.set_weight(i32::MAX);
        assert_eq!(None, font.get_embolden_level_for_render(false, 1024, 0));
        font.set_weight(i32::MIN);
        assert_eq!(Some(0), font.get_embolden_level_for_render(false, 1024, 0));
        font.set_weight(1390);
        // 58 * 2^32 / 36655
        assert_eq!(
            Some(6796019),
            font.get_embolden_level_for_render(false, i32::MIN, i32::MIN)
        );
        for angle in [i32::MIN, i32::MAX, 1, -30] {
            font.set_italic_angle(angle);
            assert_eq!(-58, font.get_skew());
        }
    }

    #[test]
    fn estimated_stem_v() {
        let mut font = SubstFont::new();
        font.set_weight(700);
        assert_eq!(140, font.get_estimated_stem_v());
    }

    #[test]
    fn is_actual_font_loaded() {
        let mut font = SubstFont::new();
        font.set_family("Times New Roman");

        let is_loaded = |name: &str| font.is_actual_font_loaded(&ByteString::from(name));
        assert!(is_loaded("timesnewroman,bold"));
        assert!(is_loaded("timesnewromanps-bold"));
        assert!(!is_loaded("arial,bold"));
    }
}
