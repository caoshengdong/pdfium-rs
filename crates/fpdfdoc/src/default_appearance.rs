// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_defaultappearance.cpp,
// cpdf_color_utils.cpp, core/fxge/cfx_color.h

//! The default appearance (/DA) of a field or an annotation: the font, its
//! size and the colour of the text.
//!
//! Left out are `GetFontSizeOrZero` and `GetColorARGB`, which only the
//! filling of forms uses.

use std::rc::Rc;

use fxcrt::ByteString;
use fxcrt::string::string_to_float;
use parser::utility::pdf_name_decode;
use parser::{Array, Dictionary, SimpleParser};

use crate::annot_list::get_field_attr_for_dict;

/// `CFX_Color`
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Color {
    #[default]
    Transparent,
    Gray(f32),
    Rgb(f32, f32, f32),
    Cmyk(f32, f32, f32, f32),
}

impl Color {
    /// `CFX_Color::MakeRGBBytes`
    pub fn from_rgb_bytes(r: u8, g: u8, b: u8) -> Self {
        Color::Rgb(
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
        )
    }

    /// `fpdfdoc::CFXColorFromArray`: the number of elements tells the
    /// colour space.
    pub fn from_array(array: &Array) -> Self {
        let at = |index| array.get_float_at(index);
        match array.size() {
            1 => Color::Gray(at(0)),
            3 => Color::Rgb(at(0), at(1), at(2)),
            4 => Color::Cmyk(at(0), at(1), at(2), at(3)),
            _ => Color::Transparent,
        }
    }
}

/// `GetDefaultAppearanceString`
fn get_default_appearance_string(
    annot_dict: &Rc<Dictionary>,
    acroform_dict: Option<&Dictionary>,
) -> ByteString {
    let default_appearance_string = get_field_attr_for_dict(annot_dict, "DA")
        .map(|object| object.get_string())
        .unwrap_or_default();
    match acroform_dict {
        Some(acroform_dict) if default_appearance_string.is_empty() => {
            acroform_dict.get_byte_string_for("DA")
        }
        _ => default_appearance_string,
    }
}

/// `FindTagParamFromStart`: finds the token `token` and leaves the parser
/// at the first of the `params` words before it.
fn find_tag_param_from_start(parser: &mut SimpleParser<'_>, token: &[u8], params: usize) -> bool {
    let params = params + 1;
    let mut positions = vec![0; params];
    let mut index = 0;
    let mut count = 0;
    parser.set_current_position(0);
    loop {
        positions[index] = parser.get_current_position();
        index = (index + 1) % params;
        count = params.min(count + 1);
        let word = parser.get_word();
        if word.is_empty() {
            return false;
        }
        if word == token {
            if count < params {
                continue;
            }
            parser.set_current_position(positions[index]);
            return true;
        }
    }
}

/// `CPDF_DefaultAppearance::FontNameAndSize`
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FontNameAndSize {
    pub name: ByteString,
    pub size: f32,
}

/// `CPDF_DefaultAppearance`
#[derive(Debug, Clone)]
pub struct DefaultAppearance {
    da: ByteString,
}

impl DefaultAppearance {
    /// `CPDF_DefaultAppearance(const ByteString&)`
    pub fn new(da: ByteString) -> Self {
        DefaultAppearance { da }
    }

    /// `CPDF_DefaultAppearance(const CPDF_Dictionary* annot_dict, const
    /// CPDF_Dictionary* acroform_dict)`: that of a field, its parents or
    /// the form.
    pub fn from_dicts(annot_dict: &Rc<Dictionary>, acroform_dict: Option<&Dictionary>) -> Self {
        Self::new(get_default_appearance_string(annot_dict, acroform_dict))
    }

    /// `CPDF_DefaultAppearance::GetFont`: `None` without a default
    /// appearance, and no name in one that does not set a font.
    pub fn get_font(&self) -> Option<FontNameAndSize> {
        if self.da.is_empty() {
            return None;
        }

        let mut syntax = SimpleParser::new(self.da.as_bytes());
        if !find_tag_param_from_start(&mut syntax, b"Tf", 2) {
            return Some(FontNameAndSize::default());
        }

        let name = pdf_name_decode(syntax.get_word().get(1..).unwrap_or_default());
        let size = string_to_float(syntax.get_word());
        Some(FontNameAndSize { name, size })
    }

    /// `CPDF_DefaultAppearance::GetColor`
    pub fn get_color(&self) -> Option<Color> {
        if self.da.is_empty() {
            return None;
        }

        let mut syntax = SimpleParser::new(self.da.as_bytes());
        if find_tag_param_from_start(&mut syntax, b"g", 1) {
            return Some(Color::Gray(string_to_float(syntax.get_word())));
        }
        if find_tag_param_from_start(&mut syntax, b"rg", 3) {
            let [r, g, b] = std::array::from_fn(|_| string_to_float(syntax.get_word()));
            return Some(Color::Rgb(r, g, b));
        }
        if find_tag_param_from_start(&mut syntax, b"k", 4) {
            let [c, m, y, k] = std::array::from_fn(|_| string_to_float(syntax.get_word()));
            return Some(Color::Cmyk(c, m, y, k));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfdoc/cpdf_defaultappearance_unittest.cpp

    use super::*;

    #[test]
    fn cpdf_default_appearance_test_find_tag_param_from_start() {
        /// Input, token, number of parameters, result, position after it.
        type Case<'a> = (&'a [u8], &'a [u8], usize, bool, u32);
        let cases: [Case<'_>; 11] = [
            // Empty strings.
            (b"", b"Tj", 1, false, 0),
            (b"", b"", 1, false, 0),
            // Empty token.
            (b"  T j", b"", 1, false, 5),
            // No parameter.
            (b"Tj", b"Tj", 1, false, 2),
            (b"(Tj", b"Tj", 1, false, 3),
            // Partial token match.
            (b"\r12\t34  56 78Tj", b"Tj", 1, false, 15),
            // Regular cases with various parameters.
            (b"\r\0abd Tj", b"Tj", 1, true, 0),
            (b"12 4 Tj 3 46 Tj", b"Tj", 1, true, 2),
            (b"er^ 2 (34) (5667) Tj", b"Tj", 2, true, 5),
            (b"<344> (232)\t343.4\n12 45 Tj", b"Tj", 3, true, 11),
            (b"1 2 3 4 5 6 7 8 cm", b"cm", 6, true, 3),
        ];
        for (input, token, params, result, position) in cases {
            let mut parser = SimpleParser::new(input);
            assert_eq!(
                find_tag_param_from_start(&mut parser, token, params),
                result,
                "{input:?}"
            );
            assert_eq!(parser.get_current_position(), position, "{input:?}");
        }
    }

    #[test]
    fn font_and_color() {
        let da = |da: &str| DefaultAppearance::new(da.into());
        assert_eq!(da("").get_font(), None);
        assert_eq!(da("").get_color(), None);
        assert_eq!(da("0 g").get_font(), Some(FontNameAndSize::default()));
        let font = da("0 0 1 rg /My#20Font 12.5 Tf").get_font().unwrap();
        assert_eq!(font.name, "My Font");
        assert_eq!(font.size, 12.5);
        assert_eq!(da("/F 1 Tf").get_color(), None);
        assert_eq!(da("/F 1 Tf .5 g").get_color(), Some(Color::Gray(0.5)));
        assert_eq!(da("0 .5 1 rg").get_color(), Some(Color::Rgb(0.0, 0.5, 1.0)));
        assert_eq!(
            da("0 .5 1 0 k").get_color(),
            Some(Color::Cmyk(0.0, 0.5, 1.0, 0.0))
        );
    }

    #[test]
    fn color_from_array() {
        let array = Array::new();
        assert_eq!(Color::from_array(&array), Color::Transparent);
        array.append(parser::Number::new_float(0.5));
        assert_eq!(Color::from_array(&array), Color::Gray(0.5));
        array.append(parser::Number::new_int(1));
        assert_eq!(Color::from_array(&array), Color::Transparent);
        array.append(parser::Number::new_int(0));
        assert_eq!(Color::from_array(&array), Color::Rgb(0.5, 1.0, 0.0));
        array.append(parser::Number::new_int(1));
        assert_eq!(Color::from_array(&array), Color::Cmyk(0.5, 1.0, 0.0, 1.0));
        assert_eq!(Color::from_rgb_bytes(255, 0, 51), Color::Rgb(1.0, 0.0, 0.2));
    }
}
