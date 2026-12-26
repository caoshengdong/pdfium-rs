// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_generateap.cpp, cpdf_generateap.h

//! `CPDF_GenerateAP`: makes the appearance streams of annotations and form
//! fields that have none.
//!
//! The streams are the same as PDFium's, byte for byte; that includes the
//! numbers, which some places write with `WriteFloat` and others with the
//! six digits of a C++ stream.
//!
//! Left out are `GenerateEmptyAP` and `GenerateDefaultAppearanceWithColor`,
//! which only the editing of annotations uses.

use std::fmt;
use std::rc::Rc;

use font::Font;
use fxcrt::system::{fxsys_is_float_bigger, fxsys_is_float_smaller, fxsys_is_float_zero};
use fxcrt::{ByteString, FloatRect, Matrix, PointF};
use page::docpagedata::DocPageData;
use parser::decode::pdf_encode_string;
use parser::utility::{pdf_name_encode, validate_font_resource_dict};
use parser::{Array, Boolean, Dictionary, Document, Name, Number, Object, Reference, Stream};

use crate::annot::{Annot, AnnotSubtype};
use crate::annot_list::get_field_attr_for_dict;
use crate::default_appearance::{Color, DefaultAppearance, FontNameAndSize};
use crate::font_map::{DEFAULT_ANSI_FONT_NAME, FontMap, init_acro_form_dict};
use crate::variable_text::{Alignment, VariableText, WordPlace};

/// `kGSDictName`
const GS_DICT_NAME: &str = "GS";

/// `pdfium::form_flags`
const TEXT_MULTILINE: u32 = 1 << 12;
const TEXT_PASSWORD: u32 = 1 << 13;
const TEXT_COMB: u32 = 1 << 24;

/// `CPDF_GenerateAP::FormType`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormType {
    TextField,
    ComboBox,
    ListBox,
}

/// A number as `WriteFloat` writes it.
struct Float(f32);

impl fmt::Display for Float {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digits = ByteString::format_float(self.0);
        f.write_str(std::str::from_utf8(&digits).unwrap_or_default())
    }
}

/// `WritePoint`
struct Point(f32, f32);

impl fmt::Display for Point {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", Float(self.0), Float(self.1))
    }
}

/// `WriteRect`
struct WholeRect<'a>(&'a FloatRect);

impl fmt::Display for WholeRect<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rect = self.0;
        let corner = Point(rect.left, rect.bottom);
        write!(f, "{corner} {}", Point(rect.width(), rect.height()))
    }
}

/// A number as `operator<<` of a C++ stream writes it: `%g`.
struct General(f32);

impl fmt::Display for General {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        /// The significant digits after the first.
        const DIGITS: i32 = 5;

        let value = self.0;
        if !value.is_finite() {
            let sign = if value.is_sign_negative() { "-" } else { "" };
            let name = if value.is_nan() { "nan" } else { "inf" };
            return write!(f, "{sign}{name}");
        }
        let trim = |number: &str| -> String {
            if !number.contains('.') {
                return number.to_owned();
            }
            number
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned()
        };
        let scientific = format!("{value:.*e}", DIGITS as usize);
        let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
        let exponent: i32 = exponent.parse().unwrap_or(0);
        if (-4..=DIGITS).contains(&exponent) {
            let decimals = (DIGITS - exponent) as usize;
            return f.write_str(&trim(&format!("{value:.decimals$}")));
        }
        let sign = if exponent < 0 { '-' } else { '+' };
        write!(f, "{}e{sign}{:02}", trim(mantissa), exponent.abs())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PaintOperation {
    Stroke,
    Fill,
}

/// `GetPDFWordString`: the bytes that show a character.
fn get_pdf_word_string(
    font_map: &FontMap<'_>,
    font_index: i32,
    word: u16,
    sub_word: u16,
) -> ByteString {
    // `ByteString::Format("%c")`, which ends at a NUL.
    let format_char = |word: u16| match word as u8 {
        0 => ByteString::default(),
        ch => ByteString::from_char(ch),
    };

    if sub_word > 0 {
        return format_char(sub_word);
    }
    let Some(pdf_font) = font_map.get_pdf_font(font_index) else {
        return ByteString::default();
    };
    let base_font_name = pdf_font.get_base_font_name();
    if *base_font_name == "Symbol" || *base_font_name == "ZapfDingbats" {
        return format_char(word);
    }
    let mut word_string = ByteString::default();
    if let Some(char_code) = pdf_font.char_code_from_unicode(u32::from(word)) {
        pdf_font.append_char(&mut word_string, char_code);
    }
    word_string
}

/// `GetWordRenderString`
fn get_word_render_string(words: &ByteString) -> ByteString {
    if words.is_empty() {
        return ByteString::default();
    }
    pdf_encode_string(words) + " Tj\n"
}

/// `GetFontSetString`
fn get_font_set_string(font_map: &FontMap<'_>, font_index: i32, font_size: f32) -> ByteString {
    // `StringFromFontNameAndSize`
    let font_name = font_map.get_pdf_font_alias(font_index);
    if font_name.is_empty() || font_size.is_nan() || font_size <= 0.0 {
        return ByteString::default();
    }
    ByteString::from("/") + pdf_name_encode(&font_name) + format!(" {} Tf\n", Float(font_size))
}

/// `SetVtFontSize`
fn set_vt_font_size(font_size: f32, vt: &mut VariableText<'_>) {
    if fxsys_is_float_zero(font_size) {
        vt.set_auto_font_size(true);
    } else {
        vt.set_font_size(font_size);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BorderStyle {
    Solid,
    Dash,
    Beveled,
    Inset,
    Underline,
}

struct BorderStyleInfo {
    width: f32,
    style: BorderStyle,
    /// `CPVT_Dash`: dash, gap and phase.
    dash_pattern: [i32; 3],
}

/// `GetBorderStyleInfo`
fn get_border_style_info(border_style_dict: Option<Rc<Dictionary>>) -> BorderStyleInfo {
    let mut info = BorderStyleInfo {
        width: 1.0,
        style: BorderStyle::Solid,
        dash_pattern: [3, 0, 0],
    };
    let Some(border_style_dict) = border_style_dict else {
        return info;
    };

    if border_style_dict.key_exist("W") {
        info.width = border_style_dict.get_float_for("W");
    }

    match border_style_dict.get_byte_string_for("S").front() {
        b'D' => info.style = BorderStyle::Dash,
        b'B' => {
            info.style = BorderStyle::Beveled;
            info.width *= 2.0;
        }
        b'I' => {
            info.style = BorderStyle::Inset;
            info.width *= 2.0;
        }
        b'U' => info.style = BorderStyle::Underline,
        _ => {}
    }

    if let Some(dash_array) = border_style_dict.get_array_for("D") {
        info.dash_pattern = std::array::from_fn(|index| dash_array.get_integer_at(index));
    }
    info
}

struct AnnotationDimensionsAndColor {
    bbox: FloatRect,
    matrix: Matrix,
    border_color: Color,
    background_color: Color,
}

/// `GetAnnotationDimensionsAndColor`, with `GetAppearanceCharacteristics`
fn get_annotation_dimensions_and_color(annot_dict: &Dictionary) -> AnnotationDimensionsAndColor {
    let mk_dict = annot_dict.get_dict_for("MK");
    let rotation = mk_dict
        .as_ref()
        .map_or(0, |mk_dict| mk_dict.get_integer_for("R"));
    let color = |key: &str| {
        mk_dict
            .as_ref()
            .and_then(|mk_dict| mk_dict.get_array_for(key))
            .map_or(Color::Transparent, |array| Color::from_array(&array))
    };

    let annot_rect = annot_dict.get_rect_for("Rect");
    let width = annot_rect.right - annot_rect.left;
    let height = annot_rect.top - annot_rect.bottom;
    let upright = FloatRect::new(0.0, 0.0, width, height);
    let sideways = FloatRect::new(0.0, 0.0, height, width);
    let (matrix, bbox) = match rotation % 360 {
        0 => (Matrix::IDENTITY, upright),
        90 => (Matrix::new(0.0, 1.0, -1.0, 0.0, width, 0.0), sideways),
        180 => (Matrix::new(-1.0, 0.0, 0.0, -1.0, width, height), upright),
        270 => (Matrix::new(0.0, -1.0, 1.0, 0.0, 0.0, height), sideways),
        _ => (Matrix::IDENTITY, FloatRect::default()),
    };
    AnnotationDimensionsAndColor {
        bbox,
        matrix,
        border_color: color("BC"),
        background_color: color("BG"),
    }
}

/// What `GetDefaultAppearanceInfo` and the code after it find in
/// `GenerateFormAP` and `GenerateFreeTextAP`: the text of an annotation.
struct TextInfo {
    /// The default resources of the form.
    dr_dict: Rc<Dictionary>,
    font_name: ByteString,
    font_size: f32,
    text_color: Color,
    font_dict: Rc<Dictionary>,
    default_font: Rc<Font>,
}

impl TextInfo {
    fn new(
        document: &Document,
        annot_dict: &Rc<Dictionary>,
        form_dict: &Dictionary,
    ) -> Option<Self> {
        let appearance = DefaultAppearance::from_dicts(annot_dict, Some(form_dict));
        let FontNameAndSize { name, size } = appearance.get_font()?;
        let text_color = appearance.get_color().unwrap_or_default();

        let dr_dict = form_dict.get_dict_for("DR")?;
        let dr_font_dict = dr_dict.get_dict_for("Font");
        if !validate_font_resource_dict(dr_font_dict.as_deref()) {
            return None;
        }

        let font_dict = get_font_from_dr_font_dict_or_generate_fallback(
            document,
            dr_font_dict.as_ref()?,
            &name,
        );
        let default_font = DocPageData::from_document(document)?.get_font(&font_dict)?;
        Some(TextInfo {
            dr_dict,
            font_name: name,
            font_size: size,
            text_color,
            font_dict,
            default_font,
        })
    }
}

/// `CloneResourcesDictIfMissingFromStream`
fn clone_resources_dict_if_missing_from_stream(
    stream_dict: &Dictionary,
    dr_dict: &Rc<Dictionary>,
) -> bool {
    if stream_dict.get_dict_for("Resources").is_some() {
        return false;
    }
    stream_dict.set_for("Resources", Object::from(dr_dict).deep_clone());
    true
}

/// `ValidateOrCreateFontResources`
fn validate_or_create_font_resources(
    document: &Document,
    stream_dict: &Dictionary,
    text: &TextInfo,
) -> bool {
    let font_resource_dict = stream_dict
        .get_or_create_dict_for("Resources")
        .get_or_create_dict_for("Font");
    if !validate_font_resource_dict(Some(&font_resource_dict)) {
        return false;
    }
    if !font_resource_dict.key_exist(&text.font_name) {
        font_resource_dict.set_for(
            &text.font_name,
            Reference::new(Some(document.holder()), text.font_dict.get_obj_num()),
        );
    }
    true
}

/// `GenerateEditAP`: the operators that show text. With
/// `use_continuous_formatting` what follows on in a line is shown at once,
/// else each character by itself.
fn generate_edit_ap(
    font_map: &FontMap<'_>,
    vt: &VariableText<'_>,
    offset: PointF,
    use_continuous_formatting: bool,
    sub_word: u16,
) -> ByteString {
    let mut edit_stream = ByteString::default();
    let mut line_stream = ByteString::default();
    let mut old_point = PointF::default();
    let mut current_font_index = -1;
    let mut old_place = WordPlace::NONE;
    let mut words = ByteString::default();

    let mut move_to = |stream: &mut ByteString, new_point: PointF| {
        if new_point != old_point {
            let delta = new_point - old_point;
            *stream += format!("{} Td\n", Point(delta.x, delta.y));
            old_point = new_point;
        }
    };

    let mut next_place = vt.next_word(&vt.get_begin_word_place());
    while let Some(place) = next_place {
        let word = vt.get_word(&place);
        if use_continuous_formatting && !word.is_some_and(|word| word.is_rtl) {
            if !place.is_same_line(&old_place) {
                if !words.is_empty() {
                    line_stream += get_word_render_string(&words);
                    edit_stream += std::mem::take(&mut line_stream);
                    words.clear();
                }
                let point = word.map(|word| word.location);
                if let Some(point) = point.or_else(|| vt.get_line_point(&place)) {
                    move_to(&mut line_stream, point + offset);
                }
            } else if let Some(word) = word
                && words.is_empty()
            {
                move_to(&mut line_stream, word.location + offset);
            }
            if let Some(word) = word {
                if word.font_index != current_font_index {
                    if !words.is_empty() {
                        line_stream += get_word_render_string(&words);
                        words.clear();
                    }
                    line_stream += get_font_set_string(font_map, word.font_index, word.font_size);
                    current_font_index = word.font_index;
                }
                words += get_pdf_word_string(font_map, current_font_index, word.word, sub_word);
            }
        } else {
            if !words.is_empty() {
                line_stream += get_word_render_string(&words);
                edit_stream += std::mem::take(&mut line_stream);
                words.clear();
            }
            if let Some(word) = word {
                move_to(&mut edit_stream, word.location + offset);
                if word.font_index != current_font_index {
                    edit_stream += get_font_set_string(font_map, word.font_index, word.font_size);
                    current_font_index = word.font_index;
                }
                edit_stream += get_word_render_string(&get_pdf_word_string(
                    font_map,
                    current_font_index,
                    word.word,
                    sub_word,
                ));
            }
        }
        old_place = place;
        next_place = vt.next_word(&place);
    }

    if !words.is_empty() {
        line_stream += get_word_render_string(&words);
        edit_stream += line_stream;
    }
    edit_stream
}

/// `GenerateColorAP`
fn generate_color_ap(color: Color, operation: PaintOperation) -> String {
    let stroke = operation == PaintOperation::Stroke;
    match color {
        Color::Rgb(r, g, b) => {
            let operator = if stroke { "RG" } else { "rg" };
            format!("{} {} {} {operator}\n", Float(r), Float(g), Float(b))
        }
        Color::Gray(gray) => {
            let operator = if stroke { "G" } else { "g" };
            format!("{} {operator}\n", Float(gray))
        }
        Color::Cmyk(c, m, y, k) => {
            let operator = if stroke { "K" } else { "k" };
            format!("{} {} {operator}\n", Point(c, m), Point(y, k))
        }
        Color::Transparent => String::new(),
    }
}

/// `GenerateBorderAP`
fn generate_border_ap(rect: &FloatRect, info: &BorderStyleInfo, border_color: Color) -> String {
    use std::fmt::Write;

    let width = info.width;
    let mut app_stream = String::new();
    if width <= 0.0 {
        return app_stream;
    }

    let FloatRect {
        left,
        bottom,
        right,
        top,
    } = *rect;
    let half_width = width / 2.0;
    let fill_color = generate_color_ap(border_color, PaintOperation::Fill);
    let stroke_color = generate_color_ap(border_color, PaintOperation::Stroke);
    let has_color = border_color != Color::Transparent;
    // Writing to a string does not fail.
    let _ = match info.style {
        BorderStyle::Solid if has_color => {
            let mut inner_rect = *rect;
            inner_rect.deflate(width, width);
            let (rect, inner_rect) = (WholeRect(rect), WholeRect(&inner_rect));
            write!(app_stream, "{fill_color}{rect} re\n{inner_rect} re f*\n")
        }
        BorderStyle::Dash if has_color => {
            let [dash, gap, phase] = info.dash_pattern;
            let left_bottom = Point(left + half_width, bottom + half_width);
            write!(
                app_stream,
                "{stroke_color}{} w [{dash} {gap}] {phase} d\n\
                 {left_bottom} m\n{} l\n{} l\n{} l\n{left_bottom} l S\n",
                Float(width),
                Point(left + half_width, top - half_width),
                Point(right - half_width, top - half_width),
                Point(right - half_width, bottom + half_width),
            )
        }
        BorderStyle::Beveled | BorderStyle::Inset => {
            let (left_top_gray, right_bottom_gray) = if info.style == BorderStyle::Beveled {
                (1.0, 0.5)
            } else {
                (0.5, 0.75)
            };
            let outer_left_bottom = Point(left + half_width, bottom + half_width);
            let outer_right_top = Point(right - half_width, top - half_width);
            let inner_left_bottom = Point(left + width, bottom + width);
            let inner_right_top = Point(right - width, top - width);
            let _ = write!(
                app_stream,
                "{}{outer_left_bottom} m\n{} l\n{outer_right_top} l\n\
                 {inner_right_top} l\n{} l\n{inner_left_bottom} l f\n",
                generate_color_ap(Color::Gray(left_top_gray), PaintOperation::Fill),
                Point(left + half_width, top - half_width),
                Point(left + width, top - width),
            );
            let _ = write!(
                app_stream,
                "{}{outer_right_top} m\n{} l\n{outer_left_bottom} l\n\
                 {inner_left_bottom} l\n{} l\n{inner_right_top} l f\n",
                generate_color_ap(Color::Gray(right_bottom_gray), PaintOperation::Fill),
                Point(right - half_width, bottom + half_width),
                Point(right - width, bottom + width),
            );
            if !has_color {
                return app_stream;
            }
            let mut inner_rect = *rect;
            inner_rect.deflate(half_width, half_width);
            let (rect, inner_rect) = (WholeRect(rect), WholeRect(&inner_rect));
            write!(app_stream, "{fill_color}{rect} re\n{inner_rect} re f*\n")
        }
        BorderStyle::Underline if has_color => write!(
            app_stream,
            "{stroke_color}{} w\n{} m\n{} l S\n",
            Float(width),
            Point(left, bottom + half_width),
            Point(right, bottom + half_width),
        ),
        _ => Ok(()),
    };
    app_stream
}

/// `GetColorStringWithDefault`: the colour that `key` has.
fn get_color_string_with_default(
    annot_dict: &Dictionary,
    key: &str,
    default_color: Color,
    operation: PaintOperation,
) -> String {
    let color = annot_dict
        .get_array_for(key)
        .map_or(default_color, |array| Color::from_array(&array));
    generate_color_ap(color, operation)
}

/// `GetBorderWidth`
fn get_border_width(dict: &Dictionary) -> f32 {
    if let Some(border_style_dict) = dict.get_dict_for("BS")
        && border_style_dict.key_exist("W")
    {
        return border_style_dict.get_float_for("W");
    }
    match dict.get_array_for("Border") {
        Some(border_array) if border_array.size() > 2 => border_array.get_float_at(2),
        _ => 1.0,
    }
}

/// `GetDashArray`
fn get_dash_array(dict: &Dictionary) -> Option<Rc<Array>> {
    if let Some(border_style_dict) = dict.get_dict_for("BS")
        && border_style_dict.get_byte_string_for("S") == "D"
    {
        return border_style_dict.get_array_for("D");
    }
    let border_array = dict.get_array_for("Border")?;
    if border_array.size() != 4 {
        return None;
    }
    border_array.get_array_at(3)
}

/// `GetDashPatternString`
fn get_dash_pattern_string(dict: &Dictionary) -> String {
    let Some(dash_array) = get_dash_array(dict).filter(|array| !array.is_empty()) else {
        return String::new();
    };
    // Support maximum of ten elements in the dash array.
    let dashes: String = (0..dash_array.size().min(10))
        .map(|i| format!("{} ", Float(dash_array.get_float_at(i))))
        .collect();
    format!("[{dashes}] 0 d\n")
}

/// `GetPopupContentsString`
fn get_popup_contents_string(
    document: &Document,
    annot_dict: &Dictionary,
    default_font: Rc<Font>,
    font_name: ByteString,
) -> ByteString {
    let title = annot_dict.get_unicode_text_for("T");
    let contents = annot_dict.get_unicode_text_for("Contents");

    let map = FontMap::new(Some(document), None, default_font, font_name);
    let mut vt = VariableText::new(&map);
    vt.set_plate_rect(annot_dict.get_rect_for("Rect"));
    vt.set_font_size(12.0);
    vt.set_auto_return(true);
    vt.set_multi_line(true);
    vt.set_text(&format!("{title}\n{contents}"));
    vt.rearrange_all();

    let content = generate_edit_ap(&map, &vt, PointF::new(3.0, -3.0), false, 0);
    if content.is_empty() {
        return content;
    }
    let color = generate_color_ap(Color::Rgb(0.0, 0.0, 0.0), PaintOperation::Fill);
    ByteString::from(format!("BT\n{color}")) + content + "ET\nQ\n"
}

/// `GenerateFallbackFontDict`
fn generate_fallback_font_dict(document: &Document) -> Rc<Dictionary> {
    let font_dict = Dictionary::new();
    document.add_indirect_object(&font_dict);
    font_dict.set_for("Type", Name::new("Font"));
    font_dict.set_for("Subtype", Name::new("Type1"));
    font_dict.set_for("BaseFont", Name::new(DEFAULT_ANSI_FONT_NAME));
    font_dict.set_for("Encoding", Name::new("WinAnsiEncoding"));
    font_dict
}

/// `GetFontFromDrFontDictOrGenerateFallback`
fn get_font_from_dr_font_dict_or_generate_fallback(
    document: &Document,
    dr_font_dict: &Dictionary,
    font_name: &ByteString,
) -> Rc<Dictionary> {
    if let Some(font_dict) = dr_font_dict.get_dict_for(font_name) {
        return font_dict;
    }

    let new_font_dict = generate_fallback_font_dict(document);
    dr_font_dict.set_for(
        font_name,
        Reference::new(Some(document.holder()), new_font_dict.get_obj_num()),
    );
    new_font_dict
}

/// `GenerateResourceFontDict`
fn generate_resource_font_dict(
    document: &Document,
    font_name: &ByteString,
    font_dict_obj_num: u32,
) -> Rc<Dictionary> {
    let resource_font_dict = Dictionary::new();
    resource_font_dict.set_for(
        font_name,
        Reference::new(Some(document.holder()), font_dict_obj_num),
    );
    resource_font_dict
}

/// `GetPaintOperatorString`
fn get_paint_operator_string(is_stroke_rect: bool, is_fill_rect: bool) -> &'static str {
    match (is_stroke_rect, is_fill_rect) {
        (true, true) => "b",
        (true, false) => "s",
        (false, true) => "f",
        (false, false) => "n",
    }
}

/// `GenerateTextSymbolAP`: a speech bubble.
fn generate_text_symbol_ap(rect: &FloatRect) -> String {
    const BORDER_WIDTH: i32 = 1;
    const HALF_WIDTH: f32 = BORDER_WIDTH as f32 / 2.0;
    const TIP_DELTA: f32 = 4.0;

    let mut app_stream = generate_color_ap(Color::Rgb(1.0, 1.0, 0.0), PaintOperation::Fill);
    app_stream += &generate_color_ap(Color::Rgb(0.0, 0.0, 0.0), PaintOperation::Stroke);
    app_stream += &format!("{BORDER_WIDTH} w\n");

    let mut outer_rect1 = *rect;
    outer_rect1.deflate(HALF_WIDTH, HALF_WIDTH);
    outer_rect1.bottom += TIP_DELTA;

    let mut outer_rect2 = outer_rect1;
    outer_rect2.left += TIP_DELTA;
    outer_rect2.right = outer_rect2.left + TIP_DELTA;
    outer_rect2.top = outer_rect2.bottom - TIP_DELTA;
    let outer_rect2_middle = (outer_rect2.left + outer_rect2.right) / 2.0;

    // Draw outer boxes.
    let outline = [
        (outer_rect1.left, outer_rect1.bottom),
        (outer_rect1.left, outer_rect1.top),
        (outer_rect1.right, outer_rect1.top),
        (outer_rect1.right, outer_rect1.bottom),
        (outer_rect2.right, outer_rect2.bottom),
        (outer_rect2_middle, outer_rect2.top),
        (outer_rect2.left, outer_rect2.bottom),
        (outer_rect1.left, outer_rect1.bottom),
    ];
    for (index, (x, y)) in outline.into_iter().enumerate() {
        let operator = if index == 0 { "m" } else { "l" };
        app_stream += &format!("{} {operator}\n", Point(x, y));
    }

    // Draw inner lines.
    let mut line_rect = outer_rect1;
    let delta_x = 2.0;
    let delta_y = (line_rect.top - line_rect.bottom) / 4.0;

    line_rect.left += delta_x;
    line_rect.right -= delta_x;
    for _ in 0..3 {
        line_rect.top -= delta_y;
        app_stream += &format!(
            "{} m\n{} l\n",
            Point(line_rect.left, line_rect.top),
            Point(line_rect.right, line_rect.top)
        );
    }
    app_stream + "B*\n"
}

/// `GenerateExtGStateDict`: the opacity of the annotation (/CA), and a
/// blend mode.
fn generate_ext_g_state_dict(annot_dict: &Dictionary, blend_mode: &str) -> Rc<Dictionary> {
    let gs_dict = Dictionary::new();
    gs_dict.set_for("Type", Name::new("ExtGState"));

    let opacity = if annot_dict.key_exist("CA") {
        annot_dict.get_float_for("CA")
    } else {
        1.0
    };
    gs_dict.set_for("CA", Number::new_float(opacity));
    gs_dict.set_for("ca", Number::new_float(opacity));
    gs_dict.set_for("AIS", Boolean::new(false));
    gs_dict.set_for("BM", Name::new(blend_mode));

    let resources_dict = Dictionary::new();
    resources_dict.set_for(GS_DICT_NAME, gs_dict);
    resources_dict
}

/// `GenerateResourcesDict` and `GenerateAndSetAPDict`: puts a stream into
/// the document and makes it the normal appearance of the annotation.
fn generate_and_set_ap_dict(
    document: &Document,
    annot_dict: &Dictionary,
    app_stream: impl Into<ByteString>,
    blend_mode: &str,
    font_resource_dict: Option<Rc<Dictionary>>,
    is_text_markup_annotation: bool,
) {
    let resources_dict = Dictionary::new();
    resources_dict.set_for(
        "ExtGState",
        generate_ext_g_state_dict(annot_dict, blend_mode),
    );
    if let Some(font_resource_dict) = font_resource_dict {
        resources_dict.set_for("Font", font_resource_dict);
    }

    let stream_dict = Dictionary::new();
    stream_dict.set_for("FormType", Number::new_int(1));
    stream_dict.set_for("Type", Name::new("XObject"));
    stream_dict.set_for("Subtype", Name::new("Form"));
    stream_dict.set_matrix_for("Matrix", &Matrix::IDENTITY);
    let rect = if is_text_markup_annotation {
        Annot::bounding_rect_from_quad_points(annot_dict)
    } else {
        annot_dict.get_rect_for("Rect")
    };
    stream_dict.set_rect_for("BBox", &rect);
    stream_dict.set_for("Resources", resources_dict);

    let normal_stream = Stream::from_data(app_stream.into().into_bytes(), stream_dict);
    let objnum = document.add_indirect_object(&normal_stream);
    annot_dict
        .get_or_create_dict_for("AP")
        .set_for("N", Reference::new(Some(document.holder()), objnum));
}

/// The number that a field, or a parent of it, has under `name`, else 0.
fn get_field_integer(annot_dict: &Rc<Dictionary>, name: &str) -> i32 {
    get_field_attr_for_dict(annot_dict, name).map_or(0, |object| object.get_integer())
}

/// The value of a field as text.
fn get_field_value(annot_dict: &Rc<Dictionary>) -> String {
    get_field_attr_for_dict(annot_dict, "V")
        .map(|object| object.get_unicode_text())
        .unwrap_or_default()
}

/// `GenerateTextFieldAP`, and what `GenerateFormAP` puts around it
fn generate_text_field_ap(
    annot_dict: &Rc<Dictionary>,
    body_rect: &FloatRect,
    text_color: Color,
    font_size: f32,
    font_map: &FontMap<'_>,
) -> ByteString {
    let value = get_field_value(annot_dict);
    let align = get_field_integer(annot_dict, "Q");
    let flags = get_field_integer(annot_dict, "Ff") as u32;
    let max_len = get_field_integer(annot_dict, "MaxLen");

    let mut vt = VariableText::new(font_map);
    vt.set_plate_rect(*body_rect);
    vt.set_alignment(Alignment::from_int(align));
    set_vt_font_size(font_size, &mut vt);

    let is_multi_line = flags & TEXT_MULTILINE != 0;
    if is_multi_line {
        vt.set_multi_line(true);
        vt.set_auto_return(true);
    }
    let mut substitute_word = 0;
    if flags & TEXT_PASSWORD != 0 {
        substitute_word = u16::from(b'*');
        vt.set_password_char(substitute_word);
    }
    let is_char_array = flags & TEXT_COMB != 0;
    if is_char_array {
        vt.set_char_array(max_len);
    } else {
        vt.set_limit_char(max_len);
    }

    vt.set_text(&value);
    vt.rearrange_all();
    let content_rect = vt.get_content_rect();
    let mut offset = PointF::default();
    if !is_multi_line {
        offset.y = (content_rect.height() - body_rect.height()) / 2.0;
    }
    let body = generate_edit_ap(font_map, &vt, offset, !is_char_array, substitute_word);
    generate_marked_text(body, &content_rect, body_rect, text_color)
}

/// The text of a text field or a free text annotation, cut off at
/// `body_rect` if it does not fit.
fn generate_marked_text(
    body: ByteString,
    content_rect: &FloatRect,
    body_rect: &FloatRect,
    text_color: Color,
) -> ByteString {
    if body.is_empty() {
        return body;
    }
    let mut app_stream = ByteString::from("/Tx BMC\nq\n");
    if content_rect.width() > body_rect.width() || content_rect.height() > body_rect.height() {
        app_stream += format!("{} re\nW\nn\n", WholeRect(body_rect));
    }
    app_stream += "BT\n";
    app_stream += generate_color_ap(text_color, PaintOperation::Fill);
    app_stream += body;
    app_stream += "ET\nQ\nEMC\n";
    app_stream
}

/// `GenerateComboBoxAP`: the value, and the button that opens the list.
fn generate_combo_box_ap(
    annot_dict: &Rc<Dictionary>,
    body_rect: &FloatRect,
    text_color: Color,
    font_size: f32,
    font_map: &FontMap<'_>,
) -> ByteString {
    let mut body_stream = ByteString::default();

    let mut button_rect = *body_rect;
    button_rect.left = button_rect.right - 13.0;
    button_rect.normalize();
    let mut edit_rect = *body_rect;
    edit_rect.right = button_rect.left;
    edit_rect.normalize();

    let mut vt = VariableText::new(font_map);
    vt.set_plate_rect(edit_rect);
    set_vt_font_size(font_size, &mut vt);
    vt.set_text(&get_field_value(annot_dict));
    vt.rearrange_all();
    let offset = PointF::new(
        0.0,
        (vt.get_content_rect().height() - edit_rect.height()) / 2.0,
    );
    let edit = generate_edit_ap(font_map, &vt, offset, true, 0);
    if !edit.is_empty() {
        body_stream += format!("/Tx BMC\nq\n{} re\nW\nn\nBT\n", WholeRect(&edit_rect));
        body_stream += generate_color_ap(text_color, PaintOperation::Fill);
        body_stream += edit;
        body_stream += "ET\nQ\nEMC\n";
    }

    if button_rect.is_empty() {
        return body_stream;
    }
    let button = generate_color_ap(Color::from_rgb_bytes(220, 220, 220), PaintOperation::Fill);
    body_stream += format!("q\n{button}{} re f\nQ\n", WholeRect(&button_rect));
    let button_border_style_info = BorderStyleInfo {
        width: 2.0,
        style: BorderStyle::Beveled,
        dash_pattern: [3, 0, 0],
    };
    let button_border =
        generate_border_ap(&button_rect, &button_border_style_info, Color::Gray(0.0));
    body_stream += format!("q\n{button_border}Q\n");

    if fxsys_is_float_bigger(button_rect.width(), 6.0)
        && fxsys_is_float_bigger(button_rect.height(), 6.0)
    {
        let x = (button_rect.left + button_rect.right) / 2.0;
        let y = (button_rect.top + button_rect.bottom) / 2.0;
        let start = Point(x - 3.0, y + 1.5);
        body_stream += format!(
            "q\n0 g\n{start} m\n{} l\n{} l\n{start} l f\n{button}Q\n",
            Point(x + 3.0, y + 1.5),
            Point(x, y - 1.5)
        );
    }
    body_stream
}

/// `GenerateListBoxAP`: the options from the first that is shown (/TI) on.
fn generate_list_box_ap(
    annot_dict: &Rc<Dictionary>,
    body_rect: &FloatRect,
    text_color: Color,
    font_size: f32,
    font_map: &FontMap<'_>,
) -> ByteString {
    let mut body_stream = ByteString::default();
    let get_array = |name| parser::object::to_array(get_field_attr_for_dict(annot_dict, name));
    let Some(opts) = get_array("Opt") else {
        return body_stream;
    };
    let selections = get_array("I");
    // A number below 0 is one above all in PDFium.
    let top = usize::try_from(get_field_integer(annot_dict, "TI")).unwrap_or(usize::MAX);

    let mut fy = body_rect.top;
    for i in top..opts.size() {
        if fxsys_is_float_smaller(fy, body_rect.bottom) {
            break;
        }

        let Some(opt) = opts.get_direct_object_at(i) else {
            continue;
        };
        let item = if opt.is_string() {
            opt.get_unicode_text()
        } else {
            opt.as_array()
                .and_then(|opt_array| opt_array.get_direct_object_at(1))
                .map(|opt_item| opt_item.get_unicode_text())
                .unwrap_or_default()
        };
        let is_selected = selections.as_ref().is_some_and(|selections| {
            (0..selections.size()).any(|s| usize::try_from(selections.get_integer_at(s)) == Ok(i))
        });

        let mut vt = VariableText::new(font_map);
        vt.set_plate_rect(FloatRect::new(body_rect.left, 0.0, body_rect.right, 0.0));
        vt.set_font_size(if fxsys_is_float_zero(font_size) {
            12.0
        } else {
            font_size
        });
        vt.set_text(&item);
        vt.rearrange_all();

        let item_height = vt.get_content_rect().height();
        let mut color = text_color;
        if is_selected {
            let item_rect = FloatRect::new(body_rect.left, fy - item_height, body_rect.right, fy);
            body_stream += format!(
                "q\n{}{} re f\nQ\n",
                generate_color_ap(Color::from_rgb_bytes(0, 51, 113), PaintOperation::Fill),
                WholeRect(&item_rect)
            );
            color = Color::Gray(1.0);
        }
        body_stream += format!("BT\n{}", generate_color_ap(color, PaintOperation::Fill));
        body_stream += generate_edit_ap(font_map, &vt, PointF::new(0.0, fy), true, 0);
        body_stream += "ET\n";
        fy -= item_height;
    }
    body_stream
}

/// How `GenerateCircleAP` and `GenerateSquareAP` begin: the colours, the
/// border and the rectangle to draw in. With the operator that ends them.
fn begin_shape_ap(annot_dict: &Dictionary) -> (String, FloatRect, &'static str) {
    let mut app_stream = format!(
        "/{GS_DICT_NAME} gs {}{}",
        get_color_string_with_default(annot_dict, "IC", Color::Transparent, PaintOperation::Fill),
        get_color_string_with_default(annot_dict, "C", BLACK, PaintOperation::Stroke)
    );

    let border_width = get_border_width(annot_dict);
    let is_stroke_rect = border_width > 0.0;
    let mut rect = annot_dict.get_rect_for("Rect");
    rect.normalize();
    if is_stroke_rect {
        app_stream += &format!("{} w ", General(border_width));
        app_stream += &get_dash_pattern_string(annot_dict);
        // Deflating rect because stroking a path entails painting all points
        // whose perpendicular distance from the path in user space is less
        // than or equal to half the line width.
        rect.deflate(border_width / 2.0, border_width / 2.0);
    }

    let is_fill_rect = annot_dict
        .get_array_for("IC")
        .is_some_and(|interior_color| !interior_color.is_empty());
    let operator = get_paint_operator_string(is_stroke_rect, is_fill_rect);
    (app_stream, rect, operator)
}

const BLACK: Color = Color::Rgb(0.0, 0.0, 0.0);

/// `GenerateCircleAP`
fn generate_circle_ap(document: &Document, annot_dict: &Dictionary) {
    let (mut app_stream, rect, operator) = begin_shape_ap(annot_dict);
    let middle_x = (rect.left + rect.right) / 2.0;
    let middle_y = (rect.top + rect.bottom) / 2.0;

    // `L` is precalculated approximate value of 4 * tan((3.14 / 2) / 4) / 3,
    // where `L` * radius is a good approximation of control points for
    // arc with 90 degrees.
    const L: f32 = 0.5523;
    let delta_x = L * rect.width() / 2.0;
    let delta_y = L * rect.height() / 2.0;

    let [left, right, top, bottom] = [rect.left, rect.right, rect.top, rect.bottom].map(General);
    let [low_x, x, high_x] = [middle_x - delta_x, middle_x, middle_x + delta_x].map(General);
    let [low_y, y, high_y] = [middle_y - delta_y, middle_y, middle_y + delta_y].map(General);
    // Starting point
    app_stream += &format!("{x} {top} m\n");
    // The four Bezier Curves
    app_stream += &format!("{high_x} {top} {right} {high_y} {right} {y} c\n");
    app_stream += &format!("{right} {low_y} {high_x} {bottom} {x} {bottom} c\n");
    app_stream += &format!("{low_x} {bottom} {left} {low_y} {left} {y} c\n");
    app_stream += &format!("{left} {high_y} {low_x} {top} {x} {top} c\n");
    app_stream += &format!("{operator}\n");
    generate_and_set_ap_dict(document, annot_dict, app_stream, "Normal", None, false);
}

/// `GenerateSquareAP`
fn generate_square_ap(document: &Document, annot_dict: &Dictionary) {
    let (mut app_stream, rect, operator) = begin_shape_ap(annot_dict);
    app_stream += &format!("{} re {operator}\n", general_rect(&rect));
    generate_and_set_ap_dict(document, annot_dict, app_stream, "Normal", None, false);
}

/// Left, bottom, width and height, for an `re`.
fn general_rect(rect: &FloatRect) -> String {
    let [left, bottom, width, height] =
        [rect.left, rect.bottom, rect.width(), rect.height()].map(General);
    format!("{left} {bottom} {width} {height}")
}

/// `GenerateFreeTextAP`
fn generate_free_text_ap(document: &Document, annot_dict: &Rc<Dictionary>) -> Option<()> {
    let form_dict = match document.get_root()?.get_dict_for("AcroForm") {
        Some(form_dict) => form_dict,
        None => init_acro_form_dict(document)?,
    };
    let text = TextInfo::new(document, annot_dict, &form_dict)?;

    let mut appearance_stream = ByteString::from(format!("/{GS_DICT_NAME} gs "));
    let border_style_info = get_border_style_info(annot_dict.get_dict_for("BS"));
    let rect = annot_dict.get_rect_for("Rect");
    let half_border_width = border_style_info.width / 2.0;
    let mut background_rect = rect;
    background_rect.deflate(half_border_width, half_border_width);
    let mut body_rect = background_rect;
    body_rect.deflate(half_border_width, half_border_width);

    if let Some(color_array) = annot_dict.get_array_for("C") {
        let color = generate_color_ap(Color::from_array(&color_array), PaintOperation::Fill);
        appearance_stream += format!("q\n{color}{} re f\nQ\n", WholeRect(&background_rect));
    }

    let border_stream = generate_border_ap(&rect, &border_style_info, text.text_color);
    if !border_stream.is_empty() {
        appearance_stream += format!("q\n{border_stream}Q\n");
    }

    let map = FontMap::new(
        Some(document),
        None,
        Rc::clone(&text.default_font),
        text.font_name.clone(),
    );
    let mut vt = VariableText::new(&map);
    vt.set_plate_rect(body_rect);
    vt.set_alignment(Alignment::from_int(annot_dict.get_integer_for("Q")));
    set_vt_font_size(text.font_size, &mut vt);
    vt.set_text(&annot_dict.get_unicode_text_for("Contents"));
    vt.rearrange_all();

    let content_rect = vt.get_content_rect();
    let offset = PointF::new(0.0, (content_rect.height() - body_rect.height()) / 2.0);
    let body = generate_edit_ap(&map, &vt, offset, true, 0);
    appearance_stream += generate_marked_text(body, &content_rect, &body_rect, text.text_color);

    let resource_font_dict =
        generate_resource_font_dict(document, &text.font_name, text.font_dict.get_obj_num());
    generate_and_set_ap_dict(
        document,
        annot_dict,
        appearance_stream,
        "Normal",
        Some(resource_font_dict),
        false,
    );
    Some(())
}

/// The text markup annotations: a colour, then something for each of the
/// /QuadPoints.
fn generate_text_markup_ap(
    document: &Document,
    annot_dict: &Dictionary,
    color: String,
    blend_mode: &str,
    draw: impl Fn(&FloatRect) -> String,
) {
    let mut app_stream = format!("/{GS_DICT_NAME} gs {color}");
    if let Some(quad_points_array) = annot_dict.get_array_for("QuadPoints") {
        for i in 0..Annot::quad_point_count(&quad_points_array) {
            let mut rect = Annot::rect_from_quad_points_array(&quad_points_array, i);
            rect.normalize();
            app_stream += &draw(&rect);
        }
    }
    generate_and_set_ap_dict(document, annot_dict, app_stream, blend_mode, None, true);
}

/// `GenerateHighlightAP`
fn generate_highlight_ap(document: &Document, annot_dict: &Dictionary) {
    let yellow = Color::Rgb(1.0, 1.0, 0.0);
    let color = get_color_string_with_default(annot_dict, "C", yellow, PaintOperation::Fill);
    generate_text_markup_ap(document, annot_dict, color, "Multiply", |rect| {
        let [left, right, top, bottom] =
            [rect.left, rect.right, rect.top, rect.bottom].map(General);
        format!("{left} {top} m {right} {top} l {right} {bottom} l {left} {bottom} l h f\n")
    });
}

/// `GenerateInkAP`
fn generate_ink_ap(document: &Document, annot_dict: &Dictionary) -> Option<()> {
    let ink_list = annot_dict
        .get_array_for("InkList")
        .filter(|ink_list| !ink_list.is_empty())?;
    let border_width = get_border_width(annot_dict);
    if border_width.is_nan() || border_width <= 0.0 {
        return None;
    }

    let mut app_stream = format!(
        "/{GS_DICT_NAME} gs {}{} w {}",
        get_color_string_with_default(annot_dict, "C", BLACK, PaintOperation::Stroke),
        General(border_width),
        get_dash_pattern_string(annot_dict)
    );

    // Set inflated rect as a new rect because paths near the border with
    // large width should not be clipped to the original rect.
    let mut rect = annot_dict.get_rect_for("Rect");
    rect.inflate(border_width / 2.0, border_width / 2.0);
    annot_dict.set_rect_for("Rect", &rect);

    for i in 0..ink_list.size() {
        let Some(coordinates_array) = ink_list.get_array_at(i) else {
            continue;
        };
        if coordinates_array.size() < 2 {
            continue;
        }
        let point = |j: usize| {
            let [x, y] = [j, j + 1].map(|j| General(coordinates_array.get_float_at(j)));
            format!("{x} {y}")
        };
        app_stream += &format!("{} m ", point(0));
        for j in (0..coordinates_array.size() - 1).step_by(2) {
            app_stream += &format!("{} l ", point(j));
        }
        app_stream += "S\n";
    }
    generate_and_set_ap_dict(document, annot_dict, app_stream, "Normal", None, false);
    Some(())
}

/// `GenerateTextAP`
fn generate_text_ap(document: &Document, annot_dict: &Dictionary) {
    const NOTE_LENGTH: f32 = 20.0;
    let rect = annot_dict.get_rect_for("Rect");
    let note_rect = FloatRect::new(
        rect.left,
        rect.bottom,
        rect.left + NOTE_LENGTH,
        rect.bottom + NOTE_LENGTH,
    );
    annot_dict.set_rect_for("Rect", &note_rect);

    let symbol = generate_text_symbol_ap(&note_rect);
    let app_stream = format!("/{GS_DICT_NAME} gs {symbol}");
    generate_and_set_ap_dict(document, annot_dict, app_stream, "Normal", None, false);
}

/// `GeneratePopupAP`
fn generate_popup_ap(document: &Document, annot_dict: &Dictionary) -> Option<()> {
    const BORDER_WIDTH: f32 = 1.0;
    let mut rect = annot_dict.get_rect_for("Rect");
    rect.normalize();
    rect.deflate(BORDER_WIDTH / 2.0, BORDER_WIDTH / 2.0);
    let app_stream = format!(
        "/{GS_DICT_NAME} gs\n{}{}{} w\n{} re b\n",
        generate_color_ap(Color::Rgb(1.0, 1.0, 0.0), PaintOperation::Fill),
        generate_color_ap(BLACK, PaintOperation::Stroke),
        General(BORDER_WIDTH),
        general_rect(&rect)
    );

    let font_dict = generate_fallback_font_dict(document);
    let default_font = DocPageData::from_document(document)?.get_font(&font_dict)?;
    let font_name = ByteString::from("FONT");
    let resource_font_dict =
        generate_resource_font_dict(document, &font_name, font_dict.get_obj_num());
    let contents = get_popup_contents_string(document, annot_dict, default_font, font_name);
    generate_and_set_ap_dict(
        document,
        annot_dict,
        ByteString::from(app_stream) + contents,
        "Normal",
        Some(resource_font_dict),
        false,
    );
    Some(())
}

/// The width of the line of `GenerateUnderlineAP`, `GenerateSquigglyAP` and
/// `GenerateStrikeOutAP`.
const LINE_WIDTH: f32 = 1.0;

/// `GenerateUnderlineAP`
fn generate_underline_ap(document: &Document, annot_dict: &Dictionary) {
    let mut color = get_color_string_with_default(annot_dict, "C", BLACK, PaintOperation::Stroke);
    if annot_dict.get_array_for("QuadPoints").is_some() {
        color += &format!("{} w ", General(LINE_WIDTH));
    }
    generate_text_markup_ap(document, annot_dict, color, "Normal", |rect| {
        let [left, right, y] = [rect.left, rect.right, rect.bottom + LINE_WIDTH].map(General);
        format!("{left} {y} m {right} {y} l S\n")
    });
}

/// `GenerateSquigglyAP`
fn generate_squiggly_ap(document: &Document, annot_dict: &Dictionary) {
    const DELTA: f32 = 2.0;
    /// PDFium has no limit. A line as long as this is no annotation of
    /// text, and beyond the precision of a float it would never end.
    const MAX_SEGMENTS: usize = 1 << 20;

    let mut color = get_color_string_with_default(annot_dict, "C", BLACK, PaintOperation::Stroke);
    if annot_dict.get_array_for("QuadPoints").is_some() {
        color += &format!("{} w ", General(LINE_WIDTH));
    }
    generate_text_markup_ap(document, annot_dict, color, "Normal", |rect| {
        let top = rect.bottom + DELTA;
        let bottom = rect.bottom;
        let mut line = format!("{} {} m ", General(rect.left), General(top));

        let mut x = rect.left + DELTA;
        let mut is_upwards = false;
        for _ in 0..MAX_SEGMENTS {
            if x.is_nan() || x >= rect.right {
                break;
            }
            let y = if is_upwards { top } else { bottom };
            line += &format!("{} {} l ", General(x), General(y));
            x += DELTA;
            is_upwards = !is_upwards;
        }

        let remainder = rect.right - (x - DELTA);
        let y = if is_upwards {
            bottom + remainder
        } else {
            top - remainder
        };
        line + &format!("{} {} l S\n", General(rect.right), General(y))
    });
}

/// `GenerateStrikeOutAP`
fn generate_strike_out_ap(document: &Document, annot_dict: &Dictionary) {
    let color = get_color_string_with_default(annot_dict, "C", BLACK, PaintOperation::Stroke);
    generate_text_markup_ap(document, annot_dict, color, "Normal", |rect| {
        let y = (rect.top + rect.bottom) / 2.0;
        let [width, left, right, y] = [LINE_WIDTH, rect.left, rect.right, y].map(General);
        format!("{width} w {left} {y} m {right} {y} l S\n")
    });
}

/// `CPDF_GenerateAP::GenerateFormAP`: makes the normal appearance of a text
/// or choice field, or makes it anew.
pub fn generate_form_ap(document: &Document, annot_dict: &Rc<Dictionary>, form_type: FormType) {
    // `None` is where PDFium returns early.
    let _ = try_generate_form_ap(document, annot_dict, form_type);
}

fn try_generate_form_ap(
    document: &Document,
    annot_dict: &Rc<Dictionary>,
    form_type: FormType,
) -> Option<()> {
    let form_dict = document.get_root()?.get_dict_for("AcroForm")?;
    let text = TextInfo::new(document, annot_dict, &form_dict)?;

    let dimensions = get_annotation_dimensions_and_color(annot_dict);
    let mut app_stream = ByteString::default();
    let background = generate_color_ap(dimensions.background_color, PaintOperation::Fill);
    if !background.is_empty() {
        app_stream += format!("q\n{background}{} re f\nQ\n", WholeRect(&dimensions.bbox));
    }
    let border_style_info = get_border_style_info(annot_dict.get_dict_for("BS"));
    let border_stream = generate_border_ap(
        &dimensions.bbox,
        &border_style_info,
        dimensions.border_color,
    );
    if !border_stream.is_empty() {
        app_stream += format!("q\n{border_stream}Q\n");
    }

    let mut body_rect = dimensions.bbox;
    body_rect.deflate(border_style_info.width, border_style_info.width);

    let ap_dict = annot_dict.get_or_create_dict_for("AP");
    let mut resources_dict = None;
    let normal_stream = match ap_dict.get_stream_for("N") {
        Some(normal_stream) => {
            let stream_dict = normal_stream.get_dict();
            if !clone_resources_dict_if_missing_from_stream(&stream_dict, &text.dr_dict)
                && !validate_or_create_font_resources(document, &stream_dict, &text)
            {
                return None;
            }
            resources_dict = stream_dict.get_dict_for("Resources");
            normal_stream
        }
        None => {
            let normal_stream = Stream::new(Dictionary::new());
            let objnum = document.add_indirect_object(&normal_stream);
            ap_dict.set_for("N", Reference::new(Some(document.holder()), objnum));
            normal_stream
        }
    };

    let map = FontMap::new(
        Some(document),
        resources_dict,
        Rc::clone(&text.default_font),
        text.font_name.clone(),
    );
    let (color, size) = (text.text_color, text.font_size);
    match form_type {
        FormType::TextField => {
            app_stream += generate_text_field_ap(annot_dict, &body_rect, color, size, &map);
        }
        FormType::ComboBox => {
            app_stream += generate_combo_box_ap(annot_dict, &body_rect, color, size, &map);
        }
        FormType::ListBox => {
            let body = generate_list_box_ap(annot_dict, &body_rect, color, size, &map);
            if !body.is_empty() {
                app_stream += format!("/Tx BMC\nq\n{} re\nW\nn\n", WholeRect(&body_rect));
                app_stream += body;
                app_stream += "Q\nEMC\n";
            }
        }
    }

    normal_stream.set_data_and_remove_filter(&app_stream);
    let stream_dict = normal_stream.get_dict();
    stream_dict.set_matrix_for("Matrix", &dimensions.matrix);
    stream_dict.set_rect_for("BBox", &dimensions.bbox);
    if !clone_resources_dict_if_missing_from_stream(&stream_dict, &text.dr_dict) {
        validate_or_create_font_resources(document, &stream_dict, &text);
    }
    Some(())
}

/// `CPDF_GenerateAP::GenerateAnnotAP`: makes the normal appearance of an
/// annotation. False if there is none for its subtype, or if something that
/// it needs is missing.
pub fn generate_annot_ap(
    document: &Document,
    annot_dict: &Rc<Dictionary>,
    subtype: AnnotSubtype,
) -> bool {
    match subtype {
        AnnotSubtype::Circle => generate_circle_ap(document, annot_dict),
        AnnotSubtype::FreeText => return generate_free_text_ap(document, annot_dict).is_some(),
        AnnotSubtype::Highlight => generate_highlight_ap(document, annot_dict),
        AnnotSubtype::Ink => return generate_ink_ap(document, annot_dict).is_some(),
        AnnotSubtype::Popup => return generate_popup_ap(document, annot_dict).is_some(),
        AnnotSubtype::Square => generate_square_ap(document, annot_dict),
        AnnotSubtype::Squiggly => generate_squiggly_ap(document, annot_dict),
        AnnotSubtype::Strikeout => generate_strike_out_ap(document, annot_dict),
        AnnotSubtype::Text => generate_text_ap(document, annot_dict),
        AnnotSubtype::Underline => generate_underline_ap(document, annot_dict),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfdoc/cpdf_generateap_unittest.cpp
    //
    // `GenerateDefaultAppearanceWithColorEncodesFontName` is not here, as
    // the function is not ported.
    //
    // The appearances of tests/resources are PDFium's own; see
    // tests/appearances.rs.

    use super::*;
    use parser::{PdfString, StreamAcc};

    const DECODED_FONT_ALIAS: &str = "My Font#41";
    const ENCODED_FONT: &str = "/My#20Font#2341 12 Tf\n";
    const DEFAULT_APPEARANCE: &str = "/My#20Font#2341 12 Tf 0 g";

    fn document() -> Rc<Document> {
        let document = Document::new(None, Some(DocPageData::new()));
        document.set_root_for_testing(Some(Dictionary::new()));
        document
    }

    fn add_acro_form_font(document: &Document, alias: &str) {
        let root = document.get_root().unwrap();
        let fonts = root
            .get_or_create_dict_for("AcroForm")
            .get_or_create_dict_for("DR")
            .get_or_create_dict_for("Font");
        let font_dict = Dictionary::new();
        let objnum = document.add_indirect_object(&font_dict);
        font_dict.set_for("Type", Name::new("Font"));
        font_dict.set_for("Subtype", Name::new("Type1"));
        font_dict.set_for("BaseFont", Name::new("Helvetica"));
        fonts.set_for(alias, Reference::new(Some(document.holder()), objnum));
    }

    fn annotation(document: &Document, subtype: &str) -> Rc<Dictionary> {
        let annot_dict = Dictionary::new();
        document.add_indirect_object(&annot_dict);
        annot_dict.set_for("Subtype", Name::new(subtype));
        annot_dict.set_rect_for("Rect", &FloatRect::new(0.0, 0.0, 100.0, 20.0));
        annot_dict.set_for("DA", PdfString::new(DEFAULT_APPEARANCE.into()));
        annot_dict
    }

    fn get_normal_appearance_stream(annot_dict: &Dictionary) -> String {
        let stream = annot_dict
            .get_dict_for("AP")
            .and_then(|ap_dict| ap_dict.get_stream_for("N"));
        let Some(stream) = stream else {
            return String::new();
        };
        let mut acc = StreamAcc::new(stream);
        acc.load_all_data_filtered();
        String::from_utf8_lossy(acc.get_span()).into_owned()
    }

    #[test]
    fn cpdf_generate_ap_test_generate_form_ap_encodes_font_name() {
        let document = document();
        add_acro_form_font(&document, DECODED_FONT_ALIAS);
        let annot_dict = annotation(&document, "Widget");
        annot_dict.set_for("V", PdfString::new("Hello".into()));

        generate_form_ap(&document, &annot_dict, FormType::TextField);
        let content = get_normal_appearance_stream(&annot_dict);
        assert!(content.contains(ENCODED_FONT), "{content}");
    }

    #[test]
    fn cpdf_generate_ap_test_generate_free_text_ap_encodes_font_name() {
        let document = document();
        add_acro_form_font(&document, DECODED_FONT_ALIAS);
        let annot_dict = annotation(&document, "FreeText");
        annot_dict.set_for("Contents", PdfString::new("Hello".into()));

        assert!(generate_annot_ap(
            &document,
            &annot_dict,
            AnnotSubtype::FreeText
        ));
        let content = get_normal_appearance_stream(&annot_dict);
        assert!(content.contains(ENCODED_FONT), "{content}");
    }

    #[test]
    fn popup() {
        let document = document();
        let annot_dict = annotation(&document, "Popup");
        annot_dict.set_for("T", PdfString::new("Me".into()));
        annot_dict.set_for("Contents", PdfString::new("Hi".into()));
        assert!(generate_annot_ap(
            &document,
            &annot_dict,
            AnnotSubtype::Popup
        ));
        let content = get_normal_appearance_stream(&annot_dict);
        let start = "/GS gs\n1 1 0 rg\n0 0 0 RG\n1 w\n0.5 0.5 99 19 re b\nBT\n0 0 0 rg\n";
        assert!(content.starts_with(start), "{content}");
        assert!(content.contains("/FONT 12 Tf\n(M) Tj\n"), "{content}");
        assert!(content.ends_with("(i) Tj\nET\nQ\n"), "{content}");
    }

    // `operator<<` of a C++ stream
    #[test]
    fn general_format() {
        for (value, text) in [
            (0.0, "0"),
            (-0.0, "-0"),
            (1.0, "1"),
            (0.1, "0.1"),
            (100.0625, "100.062"),
            (100.1875, "100.188"),
            (123_456.0, "123456"),
            (123_456.5, "123456"),
            (999_999.5, "1e+06"),
            (1_234_567.0, "1.23457e+06"),
            (0.0001, "0.0001"),
            (0.000_012_5, "1.25e-05"),
            (-2.5e20, "-2.5e+20"),
            (f32::MAX, "3.40282e+38"),
            (f32::INFINITY, "inf"),
            (f32::NEG_INFINITY, "-inf"),
        ] {
            assert_eq!(General(value).to_string(), text);
        }
    }

    // A line this long has more segments than a float can count.
    #[test]
    fn squiggly_ends() {
        let document = document();
        let annot_dict = annotation(&document, "Squiggly");
        let quad_points = Array::new();
        for value in [0.0, 9.0, 1e30, 9.0, 0.0, 0.0, 1e30, 0.0] {
            quad_points.append(Number::new_float(value));
        }
        annot_dict.set_for("QuadPoints", quad_points);
        assert!(generate_annot_ap(
            &document,
            &annot_dict,
            AnnotSubtype::Squiggly
        ));
    }
}
