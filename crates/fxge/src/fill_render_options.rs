// Copyright 2020 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/cfx_fillrenderoptions.h

//! `CFX_FillRenderOptions`: how a path is filled.

/// `CFX_FillRenderOptions::FillType`: defines how a path is filled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum FillType {
    /// `kNoFill`: no filling needed.
    #[default]
    NoFill = 0,
    /// `kEvenOdd`: use the even-odd or inverse even-odd algorithms to decide
    /// if the area needs to be filled.
    EvenOdd = 1,
    /// `kWinding`: use the winding or inverse winding algorithms to decide
    /// whether the area needs to be filled.
    Winding = 2,
}

/// `CFX_FillRenderOptions`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FillRenderOptions {
    /// Fill type.
    pub fill_type: FillType,
    /// Adjusted stroke rendering is enabled.
    pub adjust_stroke: bool,
    /// Whether anti aliasing is enabled for path rendering.
    pub aliased_path: bool,
    /// Fills with the sum of colors from both cover and source.
    pub full_cover: bool,
    /// Rect paths use anti-aliasing.
    pub rect_aa: bool,
    /// Path is stroke.
    pub stroke: bool,
    /// Renders text by filling strokes.
    pub stroke_text_mode: bool,
    /// Path is text.
    pub text_mode: bool,
    /// Path encloses zero area.
    pub zero_area: bool,
}

impl FillRenderOptions {
    /// `CFX_FillRenderOptions(FillType)`
    pub const fn new(fill_type: FillType) -> Self {
        Self {
            fill_type,
            adjust_stroke: false,
            aliased_path: false,
            full_cover: false,
            rect_aa: false,
            stroke: false,
            stroke_text_mode: false,
            text_mode: false,
            zero_area: false,
        }
    }

    /// `EvenOddOptions`
    pub const fn even_odd_options() -> Self {
        Self::new(FillType::EvenOdd)
    }

    /// `WindingOptions`
    pub const fn winding_options() -> Self {
        Self::new(FillType::Winding)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults() {
        assert_eq!(
            FillRenderOptions::default(),
            FillRenderOptions::new(FillType::NoFill)
        );
        assert_eq!(
            FillRenderOptions::even_odd_options().fill_type,
            FillType::EvenOdd
        );
        assert_eq!(
            FillRenderOptions::winding_options().fill_type,
            FillType::Winding
        );
        assert!(!FillRenderOptions::winding_options().aliased_path);
    }
}
