// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/render/cpdf_renderoptions.cpp, cpdf_renderoptions.h

//! `CPDF_RenderOptions`: how a page is drawn.

use std::rc::Rc;

use fpdfdoc::oc_context::OcContext;
use fxge::dib::{Argb, argb_encode, argb_to_bgra_struct, fxrgb2gray};
use page::pageobject::{PageObjectBase, PageObjectType};
use parser::Dictionary;

use crate::occontext::check_page_object_visible;

/// `kCacheSizeLimitBytes`
const CACHE_SIZE_LIMIT_BYTES: u32 = 100 * 1024 * 1024;

/// `CPDF_RenderOptions::Type`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ColorMode {
    #[default]
    Normal,
    Gray,
    /// Only the coverage is of interest: the content of an uncoloured tiling
    /// pattern or of a soft mask that is made of alpha.
    Alpha,
    /// Paths and text have the colours of the [`ColorScheme`].
    ForcedColor,
}

/// `CPDF_RenderOptions::Options`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Options {
    /// `bClearType`: text for the stripes of an LCD.
    pub clear_type: bool,
    /// `bNoNativeText`
    pub no_native_text: bool,
    /// `bForceHalftone`
    pub force_halftone: bool,
    /// `bRectAA`
    pub rect_aa: bool,
    /// `bBreakForMasks`: only of use for printing on Windows, where the
    /// renderer pauses at image masks. Not looked at here.
    pub break_for_masks: bool,
    /// `bNoTextSmooth`
    pub no_text_smooth: bool,
    /// `bNoPathSmooth`
    pub no_path_smooth: bool,
    /// `bNoImageSmooth`
    pub no_image_smooth: bool,
    /// `bLimitedImageCache`
    pub limited_image_cache: bool,
    /// `bConvertFillToStroke`
    pub convert_fill_to_stroke: bool,
}

/// `CPDF_RenderOptions::ColorScheme`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ColorScheme {
    pub path_fill_color: Argb,
    pub path_stroke_color: Argb,
    pub text_fill_color: Argb,
    pub text_stroke_color: Argb,
}

/// `CPDF_RenderOptions`
#[derive(Debug, Clone)]
pub struct RenderOptions {
    color_mode: ColorMode,
    draw_annots: bool,
    options: Options,
    color_scheme: ColorScheme,
    oc_context: Option<Rc<OcContext>>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOptions {
    /// `CPDF_RenderOptions()`
    pub fn new() -> Self {
        RenderOptions {
            color_mode: ColorMode::Normal,
            draw_annots: false,
            options: Options {
                clear_type: true,
                ..Options::default()
            },
            color_scheme: ColorScheme::default(),
            oc_context: None,
        }
    }

    /// `CPDF_RenderOptions::TranslateColor`
    pub fn translate_color(&self, argb: Argb) -> Argb {
        if self.color_mode_is(ColorMode::Normal) || self.color_mode_is(ColorMode::Alpha) {
            return argb;
        }

        let bgra = argb_to_bgra_struct(argb);
        let gray = fxrgb2gray(bgra.red.into(), bgra.green.into(), bgra.blue.into()) as u32;
        argb_encode(bgra.alpha.into(), gray, gray, gray)
    }

    /// `CPDF_RenderOptions::TranslateObjectFillColor`
    pub fn translate_object_fill_color(&self, argb: Argb, object_type: PageObjectType) -> Argb {
        if !self.color_mode_is(ColorMode::ForcedColor) {
            return self.translate_color(argb);
        }
        match object_type {
            PageObjectType::Path => self.color_scheme.path_fill_color,
            PageObjectType::Text => self.color_scheme.text_fill_color,
            _ => argb,
        }
    }

    /// `CPDF_RenderOptions::TranslateObjectStrokeColor`
    pub fn translate_object_stroke_color(&self, argb: Argb, object_type: PageObjectType) -> Argb {
        if !self.color_mode_is(ColorMode::ForcedColor) {
            return self.translate_color(argb);
        }
        match object_type {
            PageObjectType::Path => self.color_scheme.path_stroke_color,
            PageObjectType::Text => self.color_scheme.text_stroke_color,
            _ => argb,
        }
    }

    /// `CPDF_RenderOptions::SetColorScheme`
    pub fn set_color_scheme(&mut self, color_scheme: ColorScheme) {
        self.color_scheme = color_scheme;
    }

    /// `CPDF_RenderOptions::SetColorMode`
    pub fn set_color_mode(&mut self, mode: ColorMode) {
        self.color_mode = mode;
    }

    /// `CPDF_RenderOptions::ColorModeIs`
    pub fn color_mode_is(&self, mode: ColorMode) -> bool {
        self.color_mode == mode
    }

    /// `CPDF_RenderOptions::GetOptions`
    pub fn get_options(&self) -> &Options {
        &self.options
    }

    /// `CPDF_RenderOptions::GetOptions`, to change them.
    pub fn get_options_mut(&mut self) -> &mut Options {
        &mut self.options
    }

    /// `CPDF_RenderOptions::GetCacheSizeLimit`: how many bytes of images may
    /// stay in the cache of a page with
    /// [`limited_image_cache`](Options::limited_image_cache).
    pub fn get_cache_size_limit(&self) -> u32 {
        CACHE_SIZE_LIMIT_BYTES
    }

    /// `CPDF_RenderOptions::CheckOCGDictVisible`
    pub fn check_ocg_dict_visible(&self, oc: &Rc<Dictionary>) -> bool {
        self.oc_context
            .as_ref()
            .is_none_or(|context| context.check_ocg_dict_visible(Some(oc)))
    }

    /// `CPDF_RenderOptions::CheckPageObjectVisible`
    pub fn check_page_object_visible(&self, object: &PageObjectBase) -> bool {
        self.oc_context
            .as_ref()
            .is_none_or(|context| check_page_object_visible(context, object))
    }

    /// `CPDF_RenderOptions::SetDrawAnnots`
    pub fn set_draw_annots(&mut self, draw: bool) {
        self.draw_annots = draw;
    }

    /// `CPDF_RenderOptions::GetDrawAnnots`
    pub fn get_draw_annots(&self) -> bool {
        self.draw_annots
    }

    /// `CPDF_RenderOptions::SetOCContext`
    pub fn set_oc_context(&mut self, context: Option<Rc<OcContext>>) {
        self.oc_context = context;
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;

    #[test]
    fn colors() {
        let mut options = RenderOptions::new();
        assert!(options.get_options().clear_type);
        let argb = 0x80ff_0000;
        assert_eq!(options.translate_color(argb), argb);
        options.set_color_mode(ColorMode::Alpha);
        assert_eq!(options.translate_color(argb), argb);
        options.set_color_mode(ColorMode::Gray);
        assert_eq!(options.translate_color(argb), 0x804c_4c4c);
        options.set_color_mode(ColorMode::ForcedColor);
        options.set_color_scheme(ColorScheme {
            path_fill_color: 1,
            path_stroke_color: 2,
            text_fill_color: 3,
            text_stroke_color: 4,
        });
        let fill = |object_type| options.translate_object_fill_color(argb, object_type);
        let stroke = |object_type| options.translate_object_stroke_color(argb, object_type);
        assert_eq!(fill(PageObjectType::Path), 1);
        assert_eq!(stroke(PageObjectType::Path), 2);
        assert_eq!(fill(PageObjectType::Text), 3);
        assert_eq!(stroke(PageObjectType::Text), 4);
        assert_eq!(fill(PageObjectType::Image), argb);
        assert_eq!(stroke(PageObjectType::Shading), argb);
    }
}
