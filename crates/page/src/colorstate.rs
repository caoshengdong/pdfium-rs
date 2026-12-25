// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_colorstate.cpp,
// cpdf_colorstate.h

//! The colours of the graphics state: the fill and the stroke colour, each
//! with the `FX_COLORREF` it was last computed to.
//!
//! The state is shared between copies until one of them is changed
//! (`SharedCopyOnWrite` in PDFium, an `Rc` that is made unique here).

use std::rc::Rc;

use crate::color::Color;
use crate::colorspace::{ColorSpace, Family};
use crate::fxge_standin::ColorRef;
use crate::pattern::Pattern;

/// `CPDF_ColorState::ColorData`
#[derive(Debug, Clone, Default)]
struct ColorData {
    fill_color_ref: ColorRef,
    stroke_color_ref: ColorRef,
    fill_color: Color,
    stroke_color: Color,
}

impl ColorData {
    /// `CPDF_ColorState::ColorData::SetDefault`
    fn set_default(&mut self) {
        self.fill_color_ref = 0;
        self.stroke_color_ref = 0;
        self.fill_color
            .set_color_space(ColorSpace::get_stock_cs(Family::DeviceGray));
        self.stroke_color
            .set_color_space(ColorSpace::get_stock_cs(Family::DeviceGray));
    }
}

/// The `FX_COLORREF` of a colour that has none: a pattern, or a value the
/// colour space has no colour for.
const NO_COLOR: ColorRef = 0xFFFF_FFFF;

/// `CPDF_ColorState`
#[derive(Debug, Clone, Default)]
pub struct ColorState {
    ref_: Option<Rc<ColorData>>,
}

impl ColorState {
    /// `CPDF_ColorState()`: a state that has no data yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// `CPDF_ColorState::Emplace`: new data, with colours that are null.
    pub fn emplace(&mut self) {
        self.ref_ = Some(Rc::new(ColorData::default()));
    }

    /// `SharedCopyOnWrite::GetPrivateCopy`: the data, made if there is
    /// none and copied if it is shared.
    fn get_private_copy(&mut self) -> &mut ColorData {
        Rc::make_mut(self.ref_.get_or_insert_with(Default::default))
    }

    /// `CPDF_ColorState::SetDefault`: DeviceGray black for both colours.
    pub fn set_default(&mut self) {
        self.get_private_copy().set_default();
    }

    /// `CPDF_ColorState::GetFillColorRef`. (PDFium needs data here;
    /// without it this is 0.)
    pub fn get_fill_color_ref(&self) -> ColorRef {
        self.ref_.as_ref().map_or(0, |data| data.fill_color_ref)
    }

    /// `CPDF_ColorState::SetFillColorRef`
    pub fn set_fill_color_ref(&mut self, colorref: ColorRef) {
        if self.ref_.is_none() || self.get_fill_color_ref() != colorref {
            self.get_private_copy().fill_color_ref = colorref;
        }
    }

    /// `CPDF_ColorState::GetStrokeColorRef`. (PDFium needs data here;
    /// without it this is 0.)
    pub fn get_stroke_color_ref(&self) -> ColorRef {
        self.ref_.as_ref().map_or(0, |data| data.stroke_color_ref)
    }

    /// `CPDF_ColorState::SetStrokeColorRef`
    pub fn set_stroke_color_ref(&mut self, colorref: ColorRef) {
        if self.ref_.is_none() || self.get_stroke_color_ref() != colorref {
            self.get_private_copy().stroke_color_ref = colorref;
        }
    }

    /// `CPDF_ColorState::GetFillColor`
    pub fn get_fill_color(&self) -> Option<&Color> {
        self.ref_.as_ref().map(|data| &data.fill_color)
    }

    /// `CPDF_ColorState::HasFillColor`
    pub fn has_fill_color(&self) -> bool {
        self.get_fill_color().is_some_and(|color| !color.is_null())
    }

    /// `CPDF_ColorState::GetStrokeColor`
    pub fn get_stroke_color(&self) -> Option<&Color> {
        self.ref_.as_ref().map(|data| &data.stroke_color)
    }

    /// `CPDF_ColorState::HasStrokeColor`
    pub fn has_stroke_color(&self) -> bool {
        self.get_stroke_color()
            .is_some_and(|color| !color.is_null())
    }

    /// `CPDF_ColorState::CopyFillColorFrom`: copies the fill color of
    /// `that`, together with the color ref cached for it. `that` must have
    /// a ref (PDFium `CHECK`s it; here nothing happens otherwise).
    pub fn copy_fill_color_from(&mut self, that: &ColorState) {
        let Some(that_data) = &that.ref_ else {
            return;
        };
        let data = self.get_private_copy();
        data.fill_color_ref = that_data.fill_color_ref;
        data.fill_color = that_data.fill_color.clone();
    }

    /// `CPDF_ColorState::CopyStrokeColorFrom`: see
    /// [`copy_fill_color_from`](Self::copy_fill_color_from).
    pub fn copy_stroke_color_from(&mut self, that: &ColorState) {
        let Some(that_data) = &that.ref_ else {
            return;
        };
        let data = self.get_private_copy();
        data.stroke_color_ref = that_data.stroke_color_ref;
        data.stroke_color = that_data.stroke_color.clone();
    }

    /// `CPDF_ColorState::SetFillColorSpace`: also resets the color to the
    /// initial color of `colorspace`.
    pub fn set_fill_color_space(&mut self, colorspace: Rc<ColorSpace>) {
        let data = self.get_private_copy();
        data.fill_color_ref = Self::set_color_space(colorspace, &mut data.fill_color);
    }

    /// `CPDF_ColorState::SetStrokeColorSpace`: also resets the color to
    /// the initial color of `colorspace`.
    pub fn set_stroke_color_space(&mut self, colorspace: Rc<ColorSpace>) {
        let data = self.get_private_copy();
        data.stroke_color_ref = Self::set_color_space(colorspace, &mut data.stroke_color);
    }

    /// `CPDF_ColorState::SetFillColor`: the fill colour of `values` in
    /// `colorspace`; without one, in the colour space there is, which is
    /// DeviceGray if there is none. Nothing changes but the colour space
    /// when there are fewer values than components.
    pub fn set_fill_color(&mut self, colorspace: Option<Rc<ColorSpace>>, values: Vec<f32>) {
        let data = self.get_private_copy();
        if let Some(colorref) = Self::set_color(colorspace, values, &mut data.fill_color) {
            data.fill_color_ref = colorref;
        }
    }

    /// `CPDF_ColorState::SetStrokeColor`: see
    /// [`set_fill_color`](Self::set_fill_color).
    pub fn set_stroke_color(&mut self, colorspace: Option<Rc<ColorSpace>>, values: Vec<f32>) {
        let data = self.get_private_copy();
        if let Some(colorref) = Self::set_color(colorspace, values, &mut data.stroke_color) {
            data.stroke_color_ref = colorref;
        }
    }

    /// `CPDF_ColorState::SetFillPattern`: the fill colour of a pattern,
    /// with the components of the colour of an uncoloured one.
    pub fn set_fill_pattern(&mut self, pattern: Pattern, values: &[f32]) {
        let data = self.get_private_copy();
        data.fill_color_ref = Self::set_pattern(pattern, values, &mut data.fill_color);
    }

    /// `CPDF_ColorState::SetStrokePattern`: see
    /// [`set_fill_pattern`](Self::set_fill_pattern).
    pub fn set_stroke_pattern(&mut self, pattern: Pattern, values: &[f32]) {
        let data = self.get_private_copy();
        data.stroke_color_ref = Self::set_pattern(pattern, values, &mut data.stroke_color);
    }

    /// `CPDF_ColorState::HasRef`
    pub fn has_ref(&self) -> bool {
        self.ref_.is_some()
    }

    /// `CPDF_ColorState::SetColorSpace`
    fn set_color_space(colorspace: Rc<ColorSpace>, color: &mut Color) -> ColorRef {
        // This also resets `color` to the initial color of `colorspace`.
        color.set_color_space(colorspace);
        if color.is_pattern() {
            // The initial pattern paints nothing. GetColorRef() would return
            // black when there is an underlying color space.
            return NO_COLOR;
        }
        color.get_color_ref().unwrap_or(NO_COLOR)
    }

    /// `CPDF_ColorState::SetColor`
    fn set_color(
        colorspace: Option<Rc<ColorSpace>>,
        values: Vec<f32>,
        color: &mut Color,
    ) -> Option<ColorRef> {
        if let Some(colorspace) = colorspace {
            color.set_color_space(colorspace);
        } else if color.is_null() {
            color.set_color_space(ColorSpace::get_stock_cs(Family::DeviceGray));
        }
        if color.component_count() as usize > values.len() {
            return None;
        }

        if !color.is_pattern() {
            color.set_value_for_non_pattern(values);
        }
        Some(color.get_color_ref().unwrap_or(NO_COLOR))
    }

    /// `CPDF_ColorState::SetPattern`
    fn set_pattern(pattern: Pattern, values: &[f32], color: &mut Color) -> ColorRef {
        color.set_value_for_pattern(Some(pattern.clone()), values);
        if let Some(colorref) = color.get_color_ref() {
            return colorref;
        }

        match pattern.as_tiling_pattern() {
            Some(tiling) if tiling.colored() => 0x00BF_BFBF,
            _ => NO_COLOR,
        }
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/page/cpdf_colorstate_unittest.cpp
    // (Copyright 2026 The PDFium Authors), and tests of the patterns.

    use fxcrt::Matrix;
    use parser::Object;

    use super::*;
    use crate::docpagedata::DocPageData;
    use crate::fxge_standin::fxsys_bgr;
    use crate::test_support::{dict, int, name_array, nums, stream, test_document};

    const BLACK: ColorRef = fxsys_bgr(0, 0, 0);
    const RED: ColorRef = fxsys_bgr(0, 0, 255);
    const GREEN: ColorRef = fxsys_bgr(0, 255, 0);
    /// `kCmykBlack`: the initial colour of DeviceCMYK through Adobe's table.
    const CMYK_BLACK: ColorRef = fxsys_bgr(32, 31, 35);

    /// `CPDFColorStateTest::SetUp`
    fn set_up() -> ColorState {
        let mut color_state = ColorState::new();
        color_state.emplace();
        let device_rgb = ColorSpace::get_stock_cs(Family::DeviceRGB);
        color_state.set_fill_color(Some(device_rgb.clone()), vec![1.0, 0.0, 0.0]);
        color_state.set_stroke_color(Some(device_rgb), vec![0.0, 1.0, 0.0]);
        assert_eq!(RED, color_state.get_fill_color_ref());
        assert_eq!(GREEN, color_state.get_stroke_color_ref());
        color_state
    }

    #[test]
    fn copy_fill_color_from() {
        let mut color_state = set_up();
        let mut other = ColorState::new();
        other.emplace();
        other.set_fill_color_space(ColorSpace::get_stock_cs(Family::DeviceCMYK));
        other.set_stroke_color_space(ColorSpace::get_stock_cs(Family::DeviceGray));

        color_state.copy_fill_color_from(&other);
        assert_eq!(4, color_state.get_fill_color().unwrap().component_count());
        assert_eq!(CMYK_BLACK, color_state.get_fill_color_ref());
        assert_eq!(3, color_state.get_stroke_color().unwrap().component_count());
        assert_eq!(GREEN, color_state.get_stroke_color_ref());

        other.set_fill_color(
            Some(ColorSpace::get_stock_cs(Family::DeviceRGB)),
            vec![1.0, 0.0, 0.0],
        );
        assert_eq!(4, color_state.get_fill_color().unwrap().component_count());
        assert_eq!(CMYK_BLACK, color_state.get_fill_color_ref());
    }

    #[test]
    fn copy_stroke_color_from() {
        let mut color_state = set_up();
        let mut other = ColorState::new();
        other.emplace();
        other.set_fill_color_space(ColorSpace::get_stock_cs(Family::DeviceGray));
        other.set_stroke_color_space(ColorSpace::get_stock_cs(Family::DeviceCMYK));

        color_state.copy_stroke_color_from(&other);
        assert_eq!(4, color_state.get_stroke_color().unwrap().component_count());
        assert_eq!(CMYK_BLACK, color_state.get_stroke_color_ref());
        assert_eq!(3, color_state.get_fill_color().unwrap().component_count());
        assert_eq!(RED, color_state.get_fill_color_ref());

        other.set_stroke_color(
            Some(ColorSpace::get_stock_cs(Family::DeviceRGB)),
            vec![1.0, 0.0, 0.0],
        );
        assert_eq!(4, color_state.get_stroke_color().unwrap().component_count());
        assert_eq!(CMYK_BLACK, color_state.get_stroke_color_ref());
    }

    #[test]
    fn set_fill_color_space_resets_fill_color() {
        let mut color_state = set_up();
        // Applies even when the color space does not change.
        color_state.set_fill_color_space(ColorSpace::get_stock_cs(Family::DeviceRGB));
        assert_eq!(BLACK, color_state.get_fill_color_ref());
        assert_eq!(GREEN, color_state.get_stroke_color_ref());

        color_state.set_fill_color(None, vec![1.0, 0.0, 0.0]);
        assert_eq!(RED, color_state.get_fill_color_ref());

        color_state.set_fill_color_space(ColorSpace::get_stock_cs(Family::DeviceCMYK));
        assert_eq!(CMYK_BLACK, color_state.get_fill_color_ref());
        assert_eq!(GREEN, color_state.get_stroke_color_ref());
    }

    #[test]
    fn set_stroke_color_space_resets_stroke_color() {
        let mut color_state = set_up();
        // Applies even when the color space does not change.
        color_state.set_stroke_color_space(ColorSpace::get_stock_cs(Family::DeviceRGB));
        assert_eq!(BLACK, color_state.get_stroke_color_ref());
        assert_eq!(RED, color_state.get_fill_color_ref());

        color_state.set_stroke_color(None, vec![0.0, 1.0, 0.0]);
        assert_eq!(GREEN, color_state.get_stroke_color_ref());

        color_state.set_stroke_color_space(ColorSpace::get_stock_cs(Family::DeviceCMYK));
        assert_eq!(CMYK_BLACK, color_state.get_stroke_color_ref());
        assert_eq!(RED, color_state.get_fill_color_ref());
    }

    #[test]
    fn set_pattern_color_space() {
        let mut color_state = set_up();
        let pattern_cs = ColorSpace::get_stock_cs(Family::Pattern);

        color_state.set_fill_color_space(pattern_cs.clone());
        assert!(color_state.get_fill_color().unwrap().is_pattern());
        assert_eq!(NO_COLOR, color_state.get_fill_color_ref());
        assert_eq!(GREEN, color_state.get_stroke_color_ref());

        color_state.set_stroke_color_space(pattern_cs);
        assert!(color_state.get_stroke_color().unwrap().is_pattern());
        assert_eq!(NO_COLOR, color_state.get_stroke_color_ref());
    }

    #[test]
    fn set_pattern_color_space_with_underlying_color_space() {
        let mut color_state = set_up();
        // The underlying DeviceRGB maps the initial color components to black.
        let doc = test_document();
        let pattern_array: Object = name_array(&["Pattern", "DeviceRGB"]).into();
        let pattern_cs = DocPageData::from_document(&doc)
            .unwrap()
            .get_color_space(Some(&pattern_array), None)
            .unwrap();
        assert_eq!(Family::Pattern, pattern_cs.get_family());
        // 1 for the pattern, plus 3 for DeviceRGB.
        assert_eq!(4, pattern_cs.component_count());

        color_state.set_fill_color_space(pattern_cs.clone());
        assert!(color_state.get_fill_color().unwrap().is_pattern());
        assert_eq!(NO_COLOR, color_state.get_fill_color_ref());
        assert_eq!(GREEN, color_state.get_stroke_color_ref());

        color_state.set_stroke_color_space(pattern_cs);
        assert!(color_state.get_stroke_color().unwrap().is_pattern());
        assert_eq!(NO_COLOR, color_state.get_stroke_color_ref());
    }

    // The tests below are not PDFium's.

    #[test]
    fn state_without_data() {
        let state = ColorState::new();
        assert!(!state.has_ref());
        assert!(state.get_fill_color().is_none());
        assert!(!state.has_fill_color());
        assert!(!state.has_stroke_color());
        assert_eq!(state.get_fill_color_ref(), 0);

        let mut state = ColorState::new();
        state.emplace();
        assert!(state.has_ref());
        assert!(!state.has_fill_color());
        state.set_default();
        assert!(state.has_fill_color());
        assert!(state.has_stroke_color());
        assert!(state.get_fill_color().unwrap().is_color_space_gray());
        assert_eq!(state.get_fill_color_ref(), 0);
    }

    #[test]
    fn copies_share_until_changed() {
        let color_state = set_up();
        let mut copy = color_state.clone();
        copy.set_fill_color_ref(RED);
        // Nothing changed: the data is still shared.
        assert!(Rc::ptr_eq(
            color_state.ref_.as_ref().unwrap(),
            copy.ref_.as_ref().unwrap()
        ));
        copy.set_fill_color_ref(GREEN);
        assert_eq!(GREEN, copy.get_fill_color_ref());
        assert_eq!(RED, color_state.get_fill_color_ref());
        copy.set_stroke_color_ref(BLACK);
        assert_eq!(BLACK, copy.get_stroke_color_ref());
        assert_eq!(GREEN, color_state.get_stroke_color_ref());
    }

    #[test]
    fn set_color_without_color_space() {
        // A colour that is null gets DeviceGray.
        let mut state = ColorState::new();
        state.set_fill_color(None, vec![1.0]);
        assert!(state.get_fill_color().unwrap().is_color_space_gray());
        assert_eq!(state.get_fill_color_ref(), 0x00ff_ffff);
        // Too few values: the colour space is set, the ref is kept.
        state.set_fill_color(Some(ColorSpace::get_stock_cs(Family::DeviceRGB)), vec![1.0]);
        assert!(state.get_fill_color().unwrap().is_color_space_rgb());
        assert_eq!(state.get_fill_color_ref(), 0x00ff_ffff);
    }

    #[test]
    fn set_pattern() {
        let doc = test_document();
        let page_data = DocPageData::from_document(&doc).unwrap();
        let tiling = |paint_type: i32| {
            page_data
                .get_pattern(
                    stream(
                        b"",
                        vec![("PatternType", int(1)), ("PaintType", int(paint_type))],
                    )
                    .into(),
                    &Matrix::IDENTITY,
                )
                .unwrap()
        };
        let shading = page_data
            .get_pattern(
                dict(vec![("PatternType", int(2))]).into(),
                &Matrix::IDENTITY,
            )
            .unwrap();

        // A coloured tiling pattern is gray, the others have no colour.
        let mut state = set_up();
        state.set_fill_pattern(tiling(1), &[]);
        assert_eq!(state.get_fill_color_ref(), 0x00BF_BFBF);
        assert!(state.get_fill_color().unwrap().is_pattern());
        state.set_stroke_pattern(tiling(2), &[]);
        assert_eq!(state.get_stroke_color_ref(), NO_COLOR);
        state.set_fill_pattern(shading.clone(), &[]);
        assert_eq!(state.get_fill_color_ref(), NO_COLOR);
        assert!(
            state
                .get_fill_color()
                .unwrap()
                .get_pattern()
                .unwrap()
                .ptr_eq(&shading)
        );

        // An uncoloured pattern in a Pattern space that has a base colour
        // space has the colour of its components.
        let pattern_array: Object = name_array(&["Pattern", "DeviceRGB"]).into();
        let pattern_cs = page_data
            .get_color_space(Some(&pattern_array), None)
            .unwrap();
        state.set_fill_color_space(pattern_cs);
        state.set_fill_pattern(tiling(2), &[0.0, 1.0, 0.0]);
        assert_eq!(state.get_fill_color_ref(), GREEN);
        let _ = nums(&[]);
    }
}
