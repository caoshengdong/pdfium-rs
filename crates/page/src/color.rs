// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_color.cpp, cpdf_color.h

//! A colour: a colour space and a value in it.

use std::rc::Rc;

use fxcrt::system::fxsys_roundf;

use crate::colorspace::{ColorSpace, Family, MAX_PATTERN_COLOR_COMPS, PatternValue};
use crate::fxge_standin::{ColorRef, RgbStruct, fxsys_bgr};
use crate::pattern::Pattern;
use crate::util::clamp;

/// The `std::variant` of `CPDF_Color::color_data_`.
#[derive(Debug, Clone, Default)]
enum ColorData {
    /// `std::monostate`
    #[default]
    Null,
    /// Used for non-pattern colorspaces.
    Values(Vec<f32>),
    /// Used for pattern colorspaces.
    Pattern(Box<PatternValue>),
}

/// `CPDF_Color`
#[derive(Debug, Clone, Default)]
pub struct Color {
    color_data: ColorData,
    cs: Option<Rc<ColorSpace>>,
}

impl Color {
    /// `CPDF_Color()`: a colour that has no colour space and no value.
    pub fn new() -> Self {
        Self::default()
    }

    /// `CPDF_Color::IsNull`: whether the colour has no value.
    pub fn is_null(&self) -> bool {
        matches!(self.color_data, ColorData::Null)
    }

    /// `CPDF_Color::IsPattern`
    pub fn is_pattern(&self) -> bool {
        self.cs.is_some() && self.is_pattern_internal()
    }

    /// `CPDF_Color::IsPatternInternal`. (PDFium needs a colour space here;
    /// without one this is false.)
    fn is_pattern_internal(&self) -> bool {
        self.cs
            .as_ref()
            .is_some_and(|cs| cs.get_family() == Family::Pattern)
    }

    /// `CPDF_Color::SetColorSpace`: sets the colour space and the initial
    /// colour of it.
    pub fn set_color_space(&mut self, colorspace: Rc<ColorSpace>) {
        self.color_data = if colorspace.get_family() == Family::Pattern {
            ColorData::Pattern(Box::default())
        } else {
            ColorData::Values(colorspace.create_buf_and_set_default_color())
        };
        self.cs = Some(colorspace);
    }

    /// `CPDF_Color::SetValueForNonPattern`. PDFium `CHECK`s that the
    /// colour space is not a pattern and that there are as many values as
    /// it has components; here nothing happens otherwise.
    pub fn set_value_for_non_pattern(&mut self, values: Vec<f32>) {
        let Some(cs) = &self.cs else {
            return;
        };
        if cs.get_family() == Family::Pattern || cs.component_count() as usize > values.len() {
            return;
        }
        self.color_data = ColorData::Values(values);
    }

    /// `CPDF_Color::SetValueForPattern`: sets the pattern, and the
    /// components of the colour of an uncoloured pattern. Nothing happens
    /// for more than [`MAX_PATTERN_COLOR_COMPS`] values. A colour that is
    /// not in a Pattern space gets the stock one.
    pub fn set_value_for_pattern(&mut self, pattern: Option<Pattern>, values: &[f32]) {
        if values.len() > MAX_PATTERN_COLOR_COMPS {
            return;
        }

        if !self.is_pattern() {
            self.set_color_space(ColorSpace::get_stock_cs(Family::Pattern));
        }

        if let ColorData::Pattern(pattern_value) = &mut self.color_data {
            pattern_value.set_pattern(pattern);
            pattern_value.set_comps(values);
        }
    }

    /// `CPDF_Color::ComponentCount`. (PDFium needs a colour space here;
    /// without one this is 0.)
    pub fn component_count(&self) -> u32 {
        self.cs.as_ref().map_or(0, |cs| cs.component_count())
    }

    /// `CPDF_Color::IsColorSpaceRGB`: whether the colour space is the
    /// stock DeviceRGB.
    pub fn is_color_space_rgb(&self) -> bool {
        self.cs
            .as_ref()
            .is_some_and(|cs| Rc::ptr_eq(cs, &ColorSpace::get_stock_cs(Family::DeviceRGB)))
    }

    /// `CPDF_Color::IsColorSpaceGray`: whether the colour space is the
    /// stock DeviceGray.
    pub fn is_color_space_gray(&self) -> bool {
        self.cs
            .as_ref()
            .is_some_and(|cs| Rc::ptr_eq(cs, &ColorSpace::get_stock_cs(Family::DeviceGray)))
    }

    /// `CPDF_Color::GetColorRef`: wrapper around [`get_rgb`](Self::get_rgb)
    /// that returns the RGB value as FX_COLORREF. The value is clamped to
    /// fit into FX_COLORREF, where the color components are 8-bit fields
    /// within an unsigned integer.
    pub fn get_color_ref(&self) -> Option<ColorRef> {
        let rgb = self.get_rgb()?;
        let r = clamp(rgb.red, 0.0, 1.0);
        let g = clamp(rgb.green, 0.0, 1.0);
        let b = clamp(rgb.blue, 0.0, 1.0);
        Some(fxsys_bgr(
            fxsys_roundf(b * 255.0) as u8,
            fxsys_roundf(g * 255.0) as u8,
            fxsys_roundf(r * 255.0) as u8,
        ))
    }

    /// `CPDF_Color::GetRGB`: the colour as RGB. `None` for a colour that
    /// has no value, a pattern without a base colour space and a value the
    /// colour space has no colour for.
    pub fn get_rgb(&self) -> Option<RgbStruct<f32>> {
        let cs = self.cs.as_ref()?;
        match &self.color_data {
            ColorData::Pattern(pattern_value) => cs.as_pattern_cs()?.get_pattern_rgb(pattern_value),
            ColorData::Values(buffer) if cs.get_family() != Family::Pattern => cs.get_rgb(buffer),
            _ => None,
        }
    }

    /// `CPDF_Color::GetPattern`. Should only be called if
    /// [`is_pattern`](Self::is_pattern) returns true.
    pub fn get_pattern(&self) -> Option<Pattern> {
        debug_assert!(self.is_pattern());
        match &self.color_data {
            ColorData::Pattern(pattern_value) => pattern_value.get_pattern(),
            _ => None,
        }
    }

    /// The colour space, if one was set. (PDFium has no such getter.)
    pub fn color_space(&self) -> Option<&Rc<ColorSpace>> {
        self.cs.as_ref()
    }

    /// The components of a colour that is not a pattern, and those of the
    /// colour of an uncoloured pattern. Empty for a colour that has no
    /// value. (PDFium has no such getter.)
    pub fn components(&self) -> &[f32] {
        match &self.color_data {
            ColorData::Null => &[],
            ColorData::Values(values) => values,
            ColorData::Pattern(pattern_value) => pattern_value.get_comps(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_color() {
        let color = Color::new();
        assert!(color.is_null());
        assert!(!color.is_pattern());
        assert_eq!(color.component_count(), 0);
        assert_eq!(color.get_rgb(), None);
        assert_eq!(color.get_color_ref(), None);
        assert!(!color.is_color_space_rgb());
        assert!(!color.is_color_space_gray());
        assert!(color.components().is_empty());
    }

    #[test]
    fn set_color_space_sets_the_initial_color() {
        let mut color = Color::new();
        color.set_color_space(ColorSpace::get_stock_cs(Family::DeviceRGB));
        assert!(!color.is_null());
        assert!(color.is_color_space_rgb());
        assert!(!color.is_color_space_gray());
        assert_eq!(color.component_count(), 3);
        assert_eq!(color.components(), [0.0, 0.0, 0.0]);
        assert_eq!(color.get_color_ref(), Some(0));

        color.set_color_space(ColorSpace::get_stock_cs(Family::DeviceGray));
        assert!(color.is_color_space_gray());
        assert_eq!(color.components(), [0.0]);
    }

    #[test]
    fn color_ref_is_bgr_and_rounded() {
        let mut color = Color::new();
        color.set_color_space(ColorSpace::get_stock_cs(Family::DeviceRGB));
        color.set_value_for_non_pattern(vec![1.0, 0.5, 0.25]);
        // 0.5 * 255 = 127.5 rounds to 128, 0.25 * 255 = 63.75 to 64.
        assert_eq!(color.get_color_ref(), Some(0x0040_80ff));
        let rgb = color.get_rgb().unwrap();
        assert_eq!((rgb.red, rgb.green, rgb.blue), (1.0, 0.5, 0.25));
        // Too few values are not taken.
        color.set_value_for_non_pattern(vec![0.0, 0.0]);
        assert_eq!(color.get_color_ref(), Some(0x0040_80ff));
        // More than needed are.
        color.set_value_for_non_pattern(vec![0.0, 0.0, 1.0, 0.5]);
        assert_eq!(color.get_color_ref(), Some(0x00ff_0000));
    }

    #[test]
    fn pattern_color() {
        let mut color = Color::new();
        color.set_color_space(ColorSpace::get_stock_cs(Family::DeviceRGB));
        // A pattern value puts the colour in the stock Pattern space.
        color.set_value_for_pattern(None, &[0.5]);
        assert!(color.is_pattern());
        assert!(!color.is_null());
        assert_eq!(color.component_count(), 1);
        assert!(color.get_pattern().is_none());
        // The stock Pattern space has no base colour space.
        assert_eq!(color.get_rgb(), None);
        assert_eq!(color.components()[0], 0.5);
        // Values for a pattern space are not taken as a colour.
        color.set_value_for_non_pattern(vec![1.0]);
        assert!(color.is_pattern());
        assert_eq!(color.get_rgb(), None);
        // More components than a pattern value holds: nothing happens.
        color.set_value_for_pattern(None, &[0.25; 17]);
        assert_eq!(color.components()[0], 0.5);

        let copy = color.clone();
        assert!(copy.is_pattern());
        assert_eq!(copy.components()[0], 0.5);
    }
}
