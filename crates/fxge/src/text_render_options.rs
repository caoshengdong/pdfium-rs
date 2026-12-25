// Copyright 2020 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/cfx_textrenderoptions.h

//! Options for drawing text.

/// `CFX_TextRenderOptions::AliasingType`: defines the options for drawing
/// pixels on the edges of the text. The values are defined in an
/// incrementing order due to the latter aliasing type's dependency on the
/// previous one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AliasingType {
    /// `kAliasing`: no transparent pixels on glyph edges.
    Aliasing,
    /// `kAntiAliasing`: may have transparent pixels on glyph edges.
    #[default]
    AntiAliasing,
    /// `kLcd`: LCD optimization, can be enabled when anti-aliasing is
    /// allowed.
    Lcd,
}

/// `CFX_TextRenderOptions`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextRenderOptions {
    /// Aliasing option for fonts.
    pub aliasing_type: AliasingType,
    /// Font is CID font.
    pub font_is_cid: bool,
    /// Using the native text output available on some platforms.
    pub native_text: bool,
}

impl Default for TextRenderOptions {
    fn default() -> Self {
        Self::new(AliasingType::AntiAliasing)
    }
}

impl TextRenderOptions {
    /// `CFX_TextRenderOptions(AliasingType)`
    pub const fn new(aliasing_type: AliasingType) -> Self {
        Self {
            aliasing_type,
            font_is_cid: false,
            native_text: true,
        }
    }

    /// `IsSmooth`: whether anti-aliasing is enabled.
    pub fn is_smooth(&self) -> bool {
        matches!(
            self.aliasing_type,
            AliasingType::AntiAliasing | AliasingType::Lcd
        )
    }
}
