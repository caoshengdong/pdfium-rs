// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdftext/cpdf_textpage.cpp, cpdf_textpage.h

//! `CPDF_TextPage`: the text of a page.
//!
//! The text objects of the page are put in order line by line. Between their
//! characters there are generated ones: a space where there is a gap, and a
//! carriage return and a line feed where a line ends. Text that is drawn twice
//! to look bold is there once, a hyphen at the end of a line is marked, text
//! that runs from right to left is in the order in which it is read, and an
//! /ActualText takes the place of the characters it belongs to.
//!
//! `CountRects` and `GetRect`, which keep the rectangles between two calls,
//! are left out: [`TextPage::get_rect_array`] returns them.

use std::fmt;
use std::ops::{Deref, Range};
use std::rc::Rc;

use font::Font;
use fxcrt::bidi::Direction;
use fxcrt::system::fxsys_is_float_zero;
use fxcrt::{ByteString, FloatRect, Matrix, PointF, SizeF, VectorF};
use page::contentmarks::ContentMarks;
use page::formobject::FormObject;
use page::page::Page;
use page::pageobject::PageObject;
use page::textobject::TextObject;

use crate::unicodenormalizationdata::{
    NORMALIZATION_BLOCKS, NORMALIZATION_INDEX, NORMALIZATION_MAP1, NORMALIZATION_MAP2,
    NORMALIZATION_MAP3, NORMALIZATION_MAP4,
};
use crate::wide;

const DEFAULT_FONT_SIZE: f32 = 1.0;
const SIZE_EPSILON: f32 = 0.01;

const SPACE: u32 = 0x20;
/// What the text has for a character that has no Unicode value, and for a
/// hyphen at the end of a line.
const NO_CHARACTER: u32 = 0xfffe;

/// `std::min`: `a` if one of the two is a NaN.
fn std_min(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}

/// `std::max`: `a` if one of the two is a NaN.
fn std_max(a: f32, b: f32) -> f32 {
    if a < b { b } else { a }
}

/// `CPDF_TextPage::CharType`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CharType {
    /// `kNormal`
    Normal,
    /// `kGenerated`: a space or a line break that is not in the file.
    Generated,
    /// `kNotUnicode`: the Unicode value is not known; it is the character
    /// code of the font instead.
    NotUnicode,
    /// `kHyphen`: a hyphen that divides a word at the end of a line. Its
    /// Unicode value is 2, and in the text it is U+FFFE.
    Hyphen,
    /// `kPiece`: a part of what one character, such as a ligature, is made
    /// of.
    Piece,
    /// `kActualText`: from an /ActualText, with a box that is a share of that
    /// of the object.
    ActualText,
}

/// A handle of a text object of a page. It has a font.
#[derive(Clone)]
struct TextObjectHandle(Rc<PageObject>);

impl TextObjectHandle {
    /// `None` for an object that is no text, and for one without a font, which
    /// the parser does not make.
    fn new(object: &Rc<PageObject>) -> Option<Self> {
        object.as_text()?.get_font()?;
        Some(TextObjectHandle(Rc::clone(object)))
    }

    fn font(&self) -> &Rc<Font> {
        // `new` has seen to it.
        self.get_font().expect("the text object has a font")
    }

    /// Whether the two are the same object.
    fn is(&self, object: &TextObject) -> bool {
        std::ptr::eq::<TextObject>(&**self, object)
    }
}

impl Deref for TextObjectHandle {
    type Target = TextObject;
    fn deref(&self) -> &TextObject {
        // `new` has seen to it.
        self.0.as_text().expect("the object is a text object")
    }
}

/// `CPDF_TextPage::CharInfo`: a character of the page.
///
/// It keeps the text object that it comes from, and with it the font.
#[derive(Clone)]
pub struct CharInfo {
    char_type: CharType,
    unicode: u32,
    char_code: Option<u32>,
    origin: PointF,
    char_box: FloatRect,
    loose_char_box: FloatRect,
    matrix: Matrix,
    text_object: Option<TextObjectHandle>,
}

impl fmt::Debug for CharInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CharInfo")
            .field("char_type", &self.char_type)
            .field("unicode", &self.unicode)
            .field("char_code", &self.char_code)
            .field("origin", &self.origin)
            .field("char_box", &self.char_box)
            .field("loose_char_box", &self.loose_char_box)
            .field("matrix", &self.matrix)
            .finish_non_exhaustive()
    }
}

impl CharInfo {
    fn new(
        char_type: CharType,
        char_code: Option<u32>,
        unicode: u32,
        origin: PointF,
        char_box: FloatRect,
        matrix: Matrix,
        text_object: Option<TextObjectHandle>,
    ) -> Self {
        let mut info = CharInfo {
            char_type,
            unicode,
            char_code,
            origin,
            char_box,
            loose_char_box: char_box,
            matrix,
            text_object,
        };
        info.loose_char_box = get_loose_bounds(&info);
        info
    }

    /// `CharInfo::char_type`
    pub fn char_type(&self) -> CharType {
        self.char_type
    }

    /// `CharInfo::char_code`: the code of the font. `None`, for
    /// `CPDF_Font::kInvalidCharCode`, if the character is generated or from an
    /// /ActualText.
    pub fn char_code(&self) -> Option<u32> {
        self.char_code
    }

    /// `CharInfo::unicode`: a `wchar_t`. It can be half of a surrogate pair,
    /// and it is 0 for a character code that means nothing.
    pub fn unicode(&self) -> u32 {
        self.unicode
    }

    /// `CharInfo::origin`: where the character stands on its baseline, in the
    /// space of the page.
    pub fn origin(&self) -> PointF {
        self.origin
    }

    /// `CharInfo::char_box`: the box around the glyph.
    pub fn char_box(&self) -> &FloatRect {
        &self.char_box
    }

    /// `CharInfo::loose_char_box`: the box as wide as the advance and as high
    /// as the font.
    pub fn loose_char_box(&self) -> &FloatRect {
        &self.loose_char_box
    }

    /// `CharInfo::matrix`: the matrix of the text object, without the font
    /// size. For a generated character it is that of the form it is in.
    pub fn matrix(&self) -> &Matrix {
        &self.matrix
    }

    /// `CharInfo::text_object`: `None` for a generated line break and some
    /// generated spaces.
    pub fn text_object(&self) -> Option<&TextObject> {
        self.text_object.as_deref()
    }
}

/// `TextPageCharSegment`: characters of the page that follow each other and
/// are in the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CharSegment {
    index: i32,
    count: i32,
}

/// `CPDF_TextPage::char_indices_`: which characters of the page the text has.
/// It does not have control characters.
#[derive(Debug, Default)]
pub(crate) struct CharIndices(Vec<CharSegment>);

impl CharIndices {
    /// The part of `CPDF_TextPage::Init` that makes them.
    fn new(char_list: &[CharInfo]) -> Self {
        let mut segments = Vec::new();
        if !char_list.is_empty() {
            segments.push(CharSegment { index: 0, count: 0 });
        }

        let mut skipped = false;
        for (i, char_info) in (0_i32..).zip(char_list) {
            let Some(last) = segments.last_mut() else {
                break;
            };
            if char_info.char_type == CharType::Generated || is_normal_character(char_info) {
                last.count += 1;
                skipped = true;
            } else if skipped {
                segments.push(CharSegment {
                    index: i + 1,
                    count: 0,
                });
                skipped = false;
            } else {
                last.index = i + 1;
            }
        }
        CharIndices(segments)
    }

    /// All of a number of characters.
    #[cfg(test)]
    pub(crate) fn all(count: i32) -> Self {
        CharIndices(vec![CharSegment { index: 0, count }])
    }

    /// `CPDF_TextPage::CharIndexFromTextIndex`: -1 if there is none.
    pub(crate) fn char_index_from_text_index(&self, text_index: i32) -> i32 {
        let mut count = 0;
        for info in &self.0 {
            count += info.count;
            if count > text_index {
                return text_index - count + info.count + info.index;
            }
        }
        -1
    }

    /// `CPDF_TextPage::TextIndexFromCharIndex`: -1 if there is none.
    pub(crate) fn text_index_from_char_index(&self, char_index: i32) -> i32 {
        let mut count = 0;
        for info in &self.0 {
            let text_index = char_index.saturating_sub(info.index);
            if text_index < info.count {
                return if text_index >= 0 {
                    text_index + count
                } else {
                    -1
                };
            }
            count += info.count;
        }
        -1
    }
}

/// `NormalizeThreshold`
fn normalize_threshold(threshold: f32, t1: i32, t2: i32, t3: i32) -> f32 {
    if threshold < t1 as f32 {
        threshold / 2.0
    } else if threshold < t2 as f32 {
        threshold / 4.0
    } else if threshold < t3 as f32 {
        threshold / 5.0
    } else {
        threshold / 6.0
    }
}

/// `CalculateBaseSpace`
fn calculate_base_space(text_obj: &TextObject, matrix: &Matrix) -> f32 {
    let items = text_obj.count_items();
    let char_space = text_obj.text_state().get_char_space();
    if char_space == 0.0 || items < 2 {
        return 0.0;
    }

    let mut has_kerning = false;
    let spacing = matrix.transform_distance(char_space);
    let font_size_h = text_obj.text_state().get_font_size_h();
    let mut base_space = spacing;
    for &kerning_val in text_obj.get_char_kernings() {
        if kerning_val != 0.0 {
            let kerning = -font_size_h * kerning_val / 1000.0;
            base_space = std_min(base_space, kerning + spacing);
            has_kerning = true;
        }
    }
    if base_space < 0.0 || (items == 2 && has_kerning) {
        return 0.0;
    }

    base_space
}

/// `CalculateBaseSpaceAdjustment`
fn calculate_base_space_adjustment(text_obj: &TextObject, matrix: &Matrix) -> f32 {
    let char_space = text_obj.text_state().get_char_space();
    if char_space > 0.001 {
        return -matrix.transform_distance(char_space);
    }
    if char_space < -0.001 {
        return matrix.transform_distance(char_space.abs());
    }
    0.0
}

/// `GetUnicodeNormalization`: what a presentation form or a compatibility
/// character is made of, or the character itself. Only the lower 16 bits are
/// looked at, and returned.
fn get_unicode_normalization(wch: u32) -> Vec<u32> {
    let wch = wch & 0xFFFF;
    let find = NORMALIZATION_INDEX
        .get(wch as usize >> 6)
        .and_then(|&block| {
            NORMALIZATION_BLOCKS.get((usize::from(block) << 6) | (wch as usize & 63))
        })
        .copied()
        .unwrap_or(0);
    let find = usize::from(find);
    let pieces: Option<&[u16]> = match find >> 12 {
        0 => None,
        8.. => NORMALIZATION_MAP1.get(find - 0x8000..find - 0x8000 + 1),
        2 => NORMALIZATION_MAP2.get(find & 0x0FFF..(find & 0x0FFF) + 2),
        3 => NORMALIZATION_MAP3.get(find & 0x0FFF..(find & 0x0FFF) + 3),
        _ => NORMALIZATION_MAP4
            .get(find & 0x0FFF..)
            .and_then(<[u16]>::split_first)
            .and_then(|(&count, rest)| rest.get(..usize::from(count))),
    };
    pieces.map_or_else(
        || vec![wch],
        |pieces| pieces.iter().copied().map(u32::from).collect(),
    )
}

/// `MaskPercentFilled`, for a mask that is given by the ranges that are set in
/// it, all between `start` and `end`. PDFium has a bit for each point of the
/// page, which can be very many.
fn mask_percent_filled(mask: &mut [Range<i32>], start: i32, end: i32) -> f32 {
    if start >= end {
        return 0.0;
    }
    mask.sort_unstable_by_key(|range| range.start);
    let mut count = 0;
    let mut filled_to = start;
    for range in mask {
        count += (range.end - range.start.max(filled_to)).max(0);
        filled_to = filled_to.max(range.end);
    }
    count as f32 / (end - start) as f32
}

/// `IsControlChar`
fn is_control_char(char_info: &CharInfo) -> bool {
    matches!(
        char_info.unicode,
        0x2 | 0x3 | 0x93 | 0x94 | 0x96 | 0x97 | 0x98 | 0xfffe
    ) && char_info.char_type != CharType::Hyphen
}

/// `IsHyphenCode`
fn is_hyphen_code(c: u32) -> bool {
    c == 0x2D || c == 0xAD
}

/// `IsNormalCharacter`
fn is_normal_character(char_info: &CharInfo) -> bool {
    if char_info.unicode != 0 {
        !is_control_char(char_info)
    } else {
        // `kInvalidCharCode` is not 0.
        char_info.char_code != Some(0)
    }
}

/// `IsRectIntersect`
fn is_rect_intersect(rect1: &FloatRect, rect2: &FloatRect) -> bool {
    let mut rect = *rect1;
    rect.intersect(rect2);
    !rect.is_empty()
}

/// `IsRightToLeft`
fn is_right_to_left(text_obj: &TextObjectHandle) -> bool {
    let font = text_obj.font();
    let str: Vec<u32> = text_obj
        .get_char_codes()
        .iter()
        .map(|&char_code| {
            let unicode = font.unicode_from_char_code_wide(char_code);
            match unicode.first() {
                None | Some(0) => char_code,
                Some(&wc) => wc,
            }
        })
        .filter(|&wc| wc != 0)
        .collect();
    wide::bidi_string(&str).overall_direction() == Direction::Right
}

/// `GetCharWidth`
fn get_char_width(char_code: Option<u32>, font: &Font) -> i32 {
    let Some(char_code) = char_code.filter(|&code| code != Font::INVALID_CHAR_CODE) else {
        return 0;
    };

    let width = font.get_char_width(char_code);
    if width > 0 {
        return width;
    }

    let mut str = ByteString::new();
    font.append_char(&mut str, char_code);
    let width = font.get_string_width(&str);
    if width > 0 {
        return width;
    }

    let rect = font.get_char_bbox(char_code);
    if !rect.valid() {
        return 0;
    }

    rect.width().max(0)
}

/// `CalculateSpaceThreshold`
fn calculate_space_threshold(font: &Font, font_size_h: f32, char_code: u32) -> f32 {
    let mut threshold = 0.0;
    if let Some(space_char_code) = font.char_code_from_unicode(SPACE) {
        threshold = font_size_h * font.get_char_width(space_char_code) as f32 / 1000.0;
    }
    if threshold > font_size_h / 3.0 {
        threshold = 0.0;
    } else {
        threshold /= 2.0;
    }
    if threshold == 0.0 {
        threshold = get_char_width(Some(char_code), font) as f32;
        threshold = normalize_threshold(threshold, 300, 500, 700);
        threshold = font_size_h * threshold / 1000.0;
    }
    threshold
}

/// `GenerateSpace`
fn generate_space(
    pos: PointF,
    last_pos: f32,
    this_width: f32,
    last_width: f32,
    threshold: f32,
) -> bool {
    if (last_pos + last_width - pos.x).abs() <= threshold {
        return false;
    }

    let threshold_pos = threshold + last_width;
    let pos_difference = pos.x - last_pos;
    if pos_difference.abs() > threshold_pos {
        return true;
    }
    if pos.x < 0.0 && -threshold_pos > pos_difference {
        return true;
    }
    pos_difference > this_width + last_width
}

/// `EndHorizontalLine`
fn end_horizontal_line(this_rect: &FloatRect, prev_rect: &FloatRect) -> bool {
    if this_rect.height() <= 4.5 || prev_rect.height() <= 4.5 {
        return false;
    }

    let top = std_min(this_rect.top, prev_rect.top);
    let bottom = std_max(this_rect.bottom, prev_rect.bottom);
    bottom >= top
}

/// `EndVerticalLine`
fn end_vertical_line(
    this_rect: &FloatRect,
    prev_rect: &FloatRect,
    curline_rect: &FloatRect,
    this_font_size: f32,
    prev_font_size: f32,
) -> bool {
    if this_rect.width() <= this_font_size * 0.1 || prev_rect.width() <= prev_font_size * 0.1 {
        return false;
    }

    let left = std_max(this_rect.left, curline_rect.left);
    let right = std_min(this_rect.right, curline_rect.right);
    right <= left
}

/// `GetFontSize`
fn get_font_size(text_object: Option<&TextObjectHandle>) -> f32 {
    text_object.map_or(DEFAULT_FONT_SIZE, |object| object.get_font_size())
}

/// `GetLooseBounds`
fn get_loose_bounds(char_info: &CharInfo) -> FloatRect {
    let tight = char_info.char_box;
    if tight.is_empty() {
        return tight;
    }

    let font_size = get_font_size(char_info.text_object.as_ref());
    if let (Some(text_object), Some(char_code)) = (&char_info.text_object, char_info.char_code)
        && !fxsys_is_float_zero(font_size)
        && char_code != Font::INVALID_CHAR_CODE
    {
        let font = text_object.font();
        let is_vert_writing = font.is_vert_writing();
        if is_vert_writing && let Some(cid_font) = font.as_cid_font() {
            let cid = cid_font.cid_from_char_code(char_code);

            let vertical_origin = cid_font.get_vert_origin(cid);
            let offset_x =
                f64::from((i32::from(vertical_origin.x) - 500) as f32 * font_size) / 1000.0;
            let offset_y = f64::from(f32::from(vertical_origin.y) * font_size) / 1000.0;
            // Note that `vert_width` is generally negative, and then so is
            // `height`.
            let vert_width = cid_font.get_vert_width(cid);
            let height = f64::from(f32::from(vert_width) * font_size) / 1000.0;

            let left = (f64::from(char_info.origin.x) + offset_x) as f32;
            let right = left + font_size;
            let top = (f64::from(char_info.origin.y) + offset_y) as f32;
            let bottom = (f64::from(top) + height) as f32;
            let mut char_box = FloatRect::new(left, bottom, right, top);
            char_box.union(&tight);
            return char_box;
        }

        let mut ascent = font.get_type_ascent();
        let mut descent = font.get_type_descent();
        let font_bbox = font.get_font_bbox();
        if font_bbox.top > font_bbox.bottom {
            ascent = ascent.min(font_bbox.top);
            descent = descent.max(font_bbox.bottom);
        }
        if ascent != descent {
            // Compute `left` and `right` based on the individual character's
            // `width`.
            let width = text_object.get_char_width(char_code);
            let inverse_matrix = char_info.matrix.get_inverse();
            let original_origin = inverse_matrix.transform(char_info.origin);
            let left = original_origin.x;
            let right = original_origin.x + if is_vert_writing { -width } else { width };

            let bottom = original_origin.y + descent as f32 * font_size / 1000.0;
            let top = original_origin.y + ascent as f32 * font_size / 1000.0;
            let mut char_box = char_info
                .matrix
                .transform_rect(&FloatRect::new(left, bottom, right, top));
            char_box.union(&tight);
            return char_box;
        }
    }

    // Fallback to the tight bounds in empty text scenarios, or bad font
    // metrics.
    tight
}

/// `CPDF_TextPage`: the characters of a page and its text.
///
/// It keeps the text objects of the page and their fonts, and not the page
/// itself. Changes of the page do not reach it.
///
/// Indices are those of the characters, from 0 to [`size`](Self::size). The
/// text does not have all of them, as [`char_index_from_text_index`] says.
///
/// [`char_index_from_text_index`]: Self::char_index_from_text_index
#[derive(Debug)]
pub struct TextPage {
    char_indices: Rc<CharIndices>,
    char_list: Vec<CharInfo>,
    text_buf: Vec<u32>,
}

impl TextPage {
    /// `CPDF_TextPage(const CPDF_Page* page, bool rtl)`: the text of a page,
    /// whose content must have been parsed. `rtl` is whether the document is
    /// read from right to left; [`load`](Self::load) looks that up.
    pub fn new(page: &Page, rtl: bool) -> Self {
        let mut builder = Builder::new(page, rtl);
        builder.process_object();
        TextPage {
            char_indices: Rc::new(CharIndices::new(&builder.char_list)),
            char_list: builder.char_list,
            text_buf: builder.text_buf,
        }
    }

    pub(crate) fn char_indices(&self) -> &Rc<CharIndices> {
        &self.char_indices
    }

    /// `CPDF_TextPage::CharIndexFromTextIndex`: the index of the character
    /// that is at `text_index` in the text.
    pub fn char_index_from_text_index(&self, text_index: usize) -> Option<usize> {
        let text_index = i32::try_from(text_index).ok()?;
        usize::try_from(self.char_indices.char_index_from_text_index(text_index)).ok()
    }

    /// `CPDF_TextPage::TextIndexFromCharIndex`: where a character is in the
    /// text; `None` for a control character.
    pub fn text_index_from_char_index(&self, char_index: usize) -> Option<usize> {
        let char_index = i32::try_from(char_index).ok()?;
        usize::try_from(self.char_indices.text_index_from_char_index(char_index)).ok()
    }

    /// `CPDF_TextPage::size` and `CPDF_TextPage::CountChars`: the number of
    /// characters.
    pub fn size(&self) -> usize {
        self.char_list.len()
    }

    /// `CPDF_TextPage::GetCharInfo`
    pub fn get_char_info(&self, index: usize) -> Option<&CharInfo> {
        self.char_list.get(index)
    }

    /// All the characters.
    pub fn char_infos(&self) -> &[CharInfo] {
        &self.char_list
    }

    /// `CPDF_TextPage::GetCharFontSize`: 1 for a character without a text
    /// object.
    pub fn get_char_font_size(&self, index: usize) -> Option<f32> {
        let char_info = self.char_list.get(index)?;
        Some(get_font_size(char_info.text_object.as_ref()))
    }

    /// `CPDF_TextPage::GetCharLooseBounds`
    pub fn get_char_loose_bounds(&self, index: usize) -> Option<FloatRect> {
        Some(self.char_list.get(index)?.loose_char_box)
    }

    /// `CPDF_TextPage::GetRectArray`: rectangles around the characters from
    /// `start` on, one for those of each text object. `count` may be greater
    /// than the number of characters there are; `usize::MAX` stands for all,
    /// as a negative number does in PDFium.
    ///
    /// Generated characters and those without an area do not count; if there
    /// are no others the result is one empty rectangle.
    pub fn get_rect_array(&self, start: usize, count: usize) -> Vec<FloatRect> {
        let mut rects = Vec::new();
        let Some(char_infos) = self.char_list.get(start..) else {
            return rects;
        };
        if count == 0 || char_infos.is_empty() {
            return rects;
        }

        let mut text_object: Option<&TextObjectHandle> = None;
        let mut rect = FloatRect::default();
        let mut is_new_rect = true;
        for char_info in char_infos.iter().take(count) {
            if char_info.char_type == CharType::Generated {
                continue;
            }
            let char_box = char_info.char_box;
            if char_box.width() < SIZE_EPSILON || char_box.height() < SIZE_EPSILON {
                continue;
            }
            let this_object = char_info.text_object.as_ref();
            if text_object.is_none() {
                text_object = this_object;
            }
            let is_same = match (text_object, this_object) {
                (Some(a), Some(b)) => Rc::ptr_eq(&a.0, &b.0),
                (None, None) => true,
                _ => false,
            };
            if !is_same {
                rects.push(rect);
                text_object = this_object;
                is_new_rect = true;
            }
            if is_new_rect {
                is_new_rect = false;
                rect = char_box;
                rect.normalize();
                continue;
            }
            rect.union(&char_box);
        }
        rects.push(rect);
        rects
    }

    /// `CPDF_TextPage::GetIndexAtPos`: the first character whose box the point
    /// is in, or else the one that is nearest and not further away than half
    /// of `tolerance`.
    pub fn get_index_at_pos(&self, point: PointF, tolerance: SizeF) -> Option<usize> {
        let mut near_pos = None;
        let mut xdif = 5000.0_f64;
        let mut ydif = 5000.0_f64;
        for (pos, char_info) in self.char_list.iter().enumerate() {
            let orig_char_rect = char_info.char_box;
            if orig_char_rect.contains_point(point) {
                return Some(pos);
            }

            if tolerance.width <= 0.0 && tolerance.height <= 0.0 {
                continue;
            }

            let mut char_rect = orig_char_rect;
            char_rect.normalize();
            let char_rect_ext = FloatRect::new(
                char_rect.left - tolerance.width / 2.0,
                char_rect.bottom - tolerance.height / 2.0,
                char_rect.right + tolerance.width / 2.0,
                char_rect.top + tolerance.height / 2.0,
            );
            if !char_rect_ext.contains_point(point) {
                continue;
            }

            let current_xdiff = f64::from(std_min(
                (point.x - char_rect.left).abs(),
                (point.x - char_rect.right).abs(),
            ));
            let current_ydiff = f64::from(std_min(
                (point.y - char_rect.bottom).abs(),
                (point.y - char_rect.top).abs(),
            ));
            if current_ydiff + current_xdiff < xdif + ydif {
                xdif = current_xdiff;
                ydif = current_ydiff;
                near_pos = Some(pos);
            }
        }
        near_pos
    }

    /// `CPDF_TextPage::GetTextByPredicate`
    fn get_text_by_predicate(&self, predicate: impl Fn(&CharInfo) -> bool) -> String {
        let mut pos_y = 0.0_f32;
        let mut is_contain_pre_char = false;
        let mut is_add_line_feed = false;
        let mut text = Vec::new();
        for char_info in &self.char_list {
            if predicate(char_info) {
                if (pos_y - char_info.origin.y).abs() > 0.0
                    && !is_contain_pre_char
                    && is_add_line_feed
                {
                    pos_y = char_info.origin.y;
                    if !text.is_empty() {
                        text.extend([0x0D, 0x0A]);
                    }
                }
                is_contain_pre_char = true;
                is_add_line_feed = false;
                if char_info.unicode != 0 {
                    text.push(char_info.unicode);
                }
            } else if char_info.unicode == SPACE {
                if is_contain_pre_char {
                    text.push(SPACE);
                    is_contain_pre_char = false;
                    is_add_line_feed = false;
                }
            } else {
                is_contain_pre_char = false;
                is_add_line_feed = true;
            }
        }
        wide::to_string(&text)
    }

    /// `CPDF_TextPage::GetTextByRect`: the text of the characters whose boxes
    /// have a part in `rect`.
    pub fn get_text_by_rect(&self, rect: &FloatRect) -> String {
        self.get_text_by_predicate(|char_info| is_rect_intersect(rect, &char_info.char_box))
    }

    /// `CPDF_TextPage::GetTextByObject`: the text of a text object, which is
    /// one of the page that this was made of.
    pub fn get_text_by_object(&self, text_obj: &TextObject) -> String {
        self.get_text_by_predicate(|char_info| {
            char_info
                .text_object
                .as_ref()
                .is_some_and(|object| object.is(text_obj))
        })
    }

    /// `CPDF_TextPage::GetPageText`: the text of `count` characters from
    /// `start` on. It does not have the control characters among them.
    pub fn get_page_text(&self, start: usize, count: usize) -> String {
        wide::to_string(self.page_text(start, count))
    }

    /// `CPDF_TextPage::GetPageText`, as it is: one entry for each character.
    pub fn get_page_text_wide(&self, start: usize, count: usize) -> Vec<u32> {
        self.page_text(start, count).to_vec()
    }

    /// `CPDF_TextPage::GetAllPageText`
    pub fn get_all_page_text(&self) -> String {
        self.get_page_text(0, self.size())
    }

    /// `CPDF_TextPage::GetAllPageText`, as it is: one entry for each
    /// character.
    pub fn get_all_page_text_wide(&self) -> Vec<u32> {
        self.get_page_text_wide(0, self.size())
    }

    /// `CPDF_TextPage::GetPageText`
    pub(crate) fn page_text(&self, start: usize, count: usize) -> &[u32] {
        if start >= self.size() || count == 0 || self.text_buf.is_empty() {
            return &[];
        }

        // If the character at `start` is a non-printing character, scan ahead
        // to the first printing character.
        let Some((start, text_start)) = (start..=self.size())
            .find_map(|start| Some((start, self.text_index_from_char_index(start)?)))
        else {
            return &[];
        };

        // If the last character is a non-printing character, scan back to the
        // last printing character. PDFium stops where the index of the
        // character is less than `text_start`; there the text ends before it
        // starts, as well.
        let count = count.min(self.size() - start);
        let Some(text_last) = (text_start..start + count)
            .rev()
            .find_map(|last| self.text_index_from_char_index(last))
        else {
            return &[];
        };

        if text_last < text_start {
            return &[];
        }

        wide::substr(&self.text_buf, text_start, text_last - text_start + 1)
    }
}

/// `CPDF_TextPage::TextOrientation`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextOrientation {
    Unknown,
    Horizontal,
    Vertical,
}

/// `CPDF_TextPage::GenerateCharacter`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GenerateCharacter {
    None,
    Space,
    LineBreak,
    Hyphen,
}

/// `CPDF_TextPage::MarkedContentState`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MarkedContentState {
    Pass,
    Done,
    Delay,
}

/// `CPDF_TextPage::TransformedTextObject`
#[derive(Clone)]
struct TransformedTextObject {
    text_obj: TextObjectHandle,
    form_matrix: Matrix,
    /// Where it is on the page as it is shown. PDFium works it out for each
    /// comparison.
    display_pos: PointF,
}

/// The members of `CPDF_TextPage` that are only used while it is made, and
/// those that are made.
struct Builder<'a> {
    page: &'a Page,
    rtl: bool,
    display_matrix: Matrix,
    char_list: Vec<CharInfo>,
    text_buf: Vec<u32>,
    temp_char_list: Vec<CharInfo>,
    temp_text_buf: Vec<u32>,
    prev_text_obj: Option<TextObjectHandle>,
    prev_matrix: Matrix,
    text_objects: Vec<TransformedTextObject>,
    textline_dir: TextOrientation,
    curline_rect: FloatRect,
}

impl<'a> Builder<'a> {
    fn new(page: &'a Page, rtl: bool) -> Self {
        Builder {
            page,
            rtl,
            display_matrix: page.get_display_matrix(),
            char_list: Vec::new(),
            text_buf: Vec::new(),
            temp_char_list: Vec::new(),
            temp_text_buf: Vec::new(),
            prev_text_obj: None,
            prev_matrix: Matrix::IDENTITY,
            text_objects: Vec::new(),
            textline_dir: TextOrientation::Unknown,
            curline_rect: FloatRect::default(),
        }
    }

    /// `CPDF_TextPage::FindTextlineFlowOrientation`
    fn find_textline_flow_orientation(&self) -> TextOrientation {
        // `pdfium::try_cast<int32_t>`
        let to_int = |size: f32| {
            (f64::from(size) > -2_147_483_649.0 && f64::from(size) < 2_147_483_648.0)
                .then_some(size as i32)
        };
        let (Some(page_width), Some(page_height)) = (
            to_int(self.page.get_page_width()),
            to_int(self.page.get_page_height()),
        ) else {
            return TextOrientation::Unknown;
        };
        if page_width <= 0 || page_height <= 0 {
            return TextOrientation::Unknown;
        }

        let mut horizontal_mask = Vec::new();
        let mut vertical_mask = Vec::new();
        let mut line_height = 0.0_f32;
        let mut start_h = page_width;
        let mut end_h = 0;
        let mut start_v = page_height;
        let mut end_v = 0;
        for page_obj in self.page.page_objects() {
            if !page_obj.is_active() || !page_obj.is_text() {
                continue;
            }

            let rect = page_obj.get_rect();
            if [rect.left, rect.right, rect.bottom, rect.top]
                .iter()
                .any(|side| !side.is_finite())
            {
                continue;
            }

            let min_h = rect.left.clamp(0.0, page_width as f32) as i32;
            let max_h = rect.right.clamp(0.0, page_width as f32) as i32;
            let min_v = rect.bottom.clamp(0.0, page_height as f32) as i32;
            let max_v = rect.top.clamp(0.0, page_height as f32) as i32;
            if min_h >= max_h || min_v >= max_v {
                continue;
            }

            horizontal_mask.push(min_h..max_h);
            vertical_mask.push(min_v..max_v);

            start_h = start_h.min(min_h);
            end_h = end_h.max(max_h);
            start_v = start_v.min(min_v);
            end_v = end_v.max(max_v);

            if line_height <= 0.0 {
                line_height = rect.height();
            }
        }
        // `pdfium::saturated_cast<int32_t>`
        let double_line_height = (2.0 * line_height) as i32;
        if end_v - start_v < double_line_height {
            return TextOrientation::Horizontal;
        }
        if end_h - start_h < double_line_height {
            return TextOrientation::Vertical;
        }

        let sum_h = mask_percent_filled(&mut horizontal_mask, start_h, end_h);
        if sum_h > 0.8 {
            return TextOrientation::Horizontal;
        }

        let sum_v = mask_percent_filled(&mut vertical_mask, start_v, end_v);
        if sum_h > sum_v {
            return TextOrientation::Horizontal;
        }
        if sum_h < sum_v {
            return TextOrientation::Vertical;
        }
        TextOrientation::Unknown
    }

    /// `CPDF_TextPage::AppendGeneratedCharacter`
    fn append_generated_character(
        &mut self,
        unicode: u32,
        form_matrix: &Matrix,
        use_temp_buffer: bool,
    ) {
        let Some(char_info) = self.generate_char_info(unicode, form_matrix) else {
            return;
        };

        if use_temp_buffer {
            self.temp_text_buf.push(unicode);
            self.temp_char_list.push(char_info);
        } else {
            self.text_buf.push(unicode);
            self.char_list.push(char_info);
        }
    }

    /// `CPDF_TextPage::ProcessObject`
    fn process_object(&mut self) {
        let page = self.page;
        if page.get_active_page_object_count() == 0 {
            return;
        }

        self.textline_dir = self.find_textline_flow_orientation();
        self.process_objects(page.page_objects(), &Matrix::IDENTITY);
        self.process_transformed_text_objects();
        self.text_objects.clear();
        self.close_temp_line();
    }

    /// The objects of the page or of a form.
    fn process_objects(&mut self, objects: &[Rc<PageObject>], form_matrix: &Matrix) {
        for (index, page_obj) in objects.iter().enumerate() {
            if !page_obj.is_active() {
                continue;
            }

            if let Some(text_obj) = TextObjectHandle::new(page_obj) {
                self.process_text_object(&text_obj, form_matrix, objects, index);
            } else if let Some(form_obj) = page_obj.as_form() {
                self.process_form_object(form_obj, form_matrix);
            }
        }
    }

    /// `CPDF_TextPage::ProcessFormObject`
    fn process_form_object(&mut self, form_obj: &FormObject, form_matrix: &Matrix) {
        let actual_form_matrix = *form_obj.form_matrix() * *form_matrix;
        self.process_objects(form_obj.form().page_objects(), &actual_form_matrix);
    }

    /// `CPDF_TextPage::AddCharInfo`
    fn add_char_info(&mut self, mut wc: u32, info: &CharInfo, is_rtl: bool) {
        if !is_normal_character(info) {
            self.char_list.push(info.clone());
            return;
        }

        if is_rtl {
            wc = wide::get_mirror_char(wc);
        }

        let mut modified_info = info.clone();
        if !is_rtl && !(0xFB00..=0xFB06).contains(&wc) {
            self.text_buf.push(wc);
            self.char_list.push(modified_info);
            return;
        }

        modified_info.char_type = CharType::Piece;
        for normalized_char in get_unicode_normalization(wc) {
            modified_info.unicode = normalized_char;
            self.text_buf.push(normalized_char);
            self.char_list.push(modified_info.clone());
        }
    }

    /// `CPDF_TextPage::CloseTempLine`
    fn close_temp_line(&mut self) {
        // The two have the same length.
        let mut str = Vec::with_capacity(self.temp_text_buf.len());
        let mut char_infos = Vec::with_capacity(self.temp_char_list.len());
        for (ch, char_info) in self
            .temp_text_buf
            .drain(..)
            .zip(self.temp_char_list.drain(..))
        {
            if ch != SPACE || str.last() != Some(&SPACE) {
                str.push(ch);
                char_infos.push(char_info);
            }
        }
        if str.is_empty() {
            return;
        }

        let mut bidi = wide::bidi_string(&str);
        if self.rtl {
            bidi.set_overall_direction_right();
        }
        let mut current_direction = bidi.overall_direction();
        for segment in &bidi {
            let range = segment.start..segment.start + segment.count;
            let (Some(str_span), Some(char_span)) = (str.get(range.clone()), char_infos.get(range))
            else {
                continue;
            };
            let chars = str_span.iter().zip(char_span);
            if segment.direction == Direction::Right
                || (segment.direction == Direction::Neutral
                    && current_direction == Direction::Right)
            {
                current_direction = Direction::Right;
                let is_actual_text = char_span
                    .first()
                    .is_some_and(|info| info.char_type == CharType::ActualText);
                if is_actual_text {
                    // Since /ActualText strings are already in logical order,
                    // pass their characters in forward order instead of
                    // reversing them.
                    for (&c, info) in chars {
                        self.add_char_info(c, info, true);
                    }
                } else {
                    for (&c, info) in chars.rev() {
                        self.add_char_info(c, info, true);
                    }
                }
            } else {
                if segment.direction != Direction::LeftWeak {
                    current_direction = Direction::Left;
                }
                for (&c, info) in chars {
                    self.add_char_info(c, info, false);
                }
            }
        }
    }

    /// `CPDF_TextPage::ProcessTextObject`: puts a text object into its line.
    fn process_text_object(
        &mut self,
        text_obj: &TextObjectHandle,
        form_matrix: &Matrix,
        obj_list: &[Rc<PageObject>],
        index: usize,
    ) {
        if text_obj.get_rect().width().abs() < SIZE_EPSILON {
            return;
        }

        let new_obj = TransformedTextObject {
            text_obj: text_obj.clone(),
            form_matrix: *form_matrix,
            display_pos: self
                .display_matrix
                .transform(form_matrix.transform(text_obj.get_pos())),
        };
        let Some(prev_obj) = self.text_objects.last() else {
            self.text_objects.push(new_obj);
            return;
        };
        if self.is_same_as_pre_text_object(text_obj, obj_list, index) {
            return;
        }

        let Some(last_item) = prev_obj.text_obj.count_items().checked_sub(1) else {
            return;
        };

        let item = prev_obj.text_obj.get_item_info(last_item);
        let mut prev_width = get_char_width(Some(item.char_code), prev_obj.text_obj.font()) as f32
            * prev_obj.text_obj.get_font_size()
            / 1000.0;

        let prev_matrix = prev_obj.text_obj.get_text_matrix() * prev_obj.form_matrix;
        prev_width = prev_matrix.transform_distance(prev_width.abs());
        let item = text_obj.get_item_info(0);
        let this_width = get_char_width(Some(item.char_code), text_obj.font()) as f32
            * text_obj.get_font_size()
            / 1000.0;

        let this_matrix = text_obj.get_text_matrix() * *form_matrix;
        let this_width = this_matrix.transform_distance(this_width.abs());

        let threshold = std_max(prev_width, this_width) / 4.0;
        let prev_pos = prev_obj.display_pos;
        let this_pos = new_obj.display_pos;
        if (this_pos.y - prev_pos.y).abs() > threshold * 2.0 {
            self.process_transformed_text_objects();
            self.text_objects.clear();
            self.text_objects.push(new_obj);
            return;
        }

        let at = self
            .text_objects
            .iter()
            .rposition(|obj| this_pos.x >= obj.display_pos.x)
            .map_or(0, |i| i + 1);
        self.text_objects.insert(at, new_obj);
    }

    /// `CPDF_TextPage::PreMarkedContent`: whether the text object has an
    /// /ActualText, and whether that was used for the object before.
    fn pre_marked_content(&self, text_obj: &TextObject) -> MarkedContentState {
        let marks = text_obj.get_content_marks();
        let content_marks_count = marks.count_items();
        if content_marks_count == 0 {
            return MarkedContentState::Pass;
        }

        // The innermost of them that has one.
        let Some(actual_text) = marks
            .iter_from_innermost()
            .find_map(|item| item.get_param()?.get_string_for("ActualText"))
        else {
            return MarkedContentState::Pass;
        };

        if let Some(prev_text_obj) = &self.prev_text_obj {
            let prev_marks = prev_text_obj.get_content_marks();
            if prev_marks.count_items() == content_marks_count {
                let innermost =
                    |marks: &ContentMarks| marks.iter_from_innermost().next()?.get_param();
                let is_same = match (innermost(prev_marks), innermost(marks)) {
                    (Some(prev), Some(this)) => Rc::ptr_eq(&prev, &this),
                    (None, None) => true,
                    _ => false,
                };
                if is_same {
                    return MarkedContentState::Done;
                }
            }
        }

        let actual_text = actual_text.get_unicode_text();
        if actual_text.is_empty() {
            return MarkedContentState::Pass;
        }

        let is_printable = |wc: char| {
            let wc = u32::from(wc);
            (wc > 0x80 && wc < 0xFFFD) || is_ascii_print(wc)
        };
        if !actual_text.chars().any(is_printable) {
            return MarkedContentState::Done;
        }

        MarkedContentState::Delay
    }

    /// `CPDF_TextPage::ProcessMarkedContent`: takes the /ActualText of the
    /// text object in place of its characters. Returns true if they are to be
    /// reversed, as they run from right to left.
    fn process_marked_content(&mut self, obj: &TransformedTextObject) -> bool {
        let text_obj = &obj.text_obj;
        // The text of the innermost dictionary, even if it has none.
        let actual_text = text_obj
            .get_content_marks()
            .iter_from_innermost()
            .find_map(|item| item.get_param())
            .map(|dict| wide::from_str(&dict.get_unicode_text_for("ActualText")))
            .unwrap_or_default();
        if actual_text.is_empty() {
            return false;
        }

        let is_rtl = is_right_to_left(text_obj)
            || (self.prev_text_obj.as_ref().is_some_and(is_right_to_left)
                && wide::bidi_string(&actual_text).overall_direction() == Direction::Right);
        let matrix = text_obj.get_text_matrix() * obj.form_matrix;
        let mut rect = *text_obj.get_rect();
        let length = actual_text.len() as f32;
        let step = if is_rtl {
            rect.left = rect.right - (rect.width() / length);
            -rect.width()
        } else {
            rect.right = rect.left + (rect.width() / length);
            rect.width()
        };

        for (k, mut wc) in actual_text.into_iter().enumerate() {
            if wc <= 0x80 && !is_ascii_print(wc) {
                wc = SPACE;
            }
            if wc >= 0xFFFD {
                continue;
            }

            let mut char_box = rect;
            char_box.translate(k as f32 * step, 0.0);
            self.temp_text_buf.push(wc);
            self.temp_char_list.push(CharInfo::new(
                CharType::ActualText,
                None,
                wc,
                text_obj.get_pos(),
                char_box,
                matrix,
                Some(text_obj.clone()),
            ));
        }
        is_rtl
    }

    /// `CPDF_TextPage::FindPreviousTextObject`
    fn find_previous_text_object(&mut self) {
        if let Some(text_object) = self
            .get_prev_char_info()
            .and_then(|info| info.text_object.clone())
        {
            self.prev_text_obj = Some(text_object);
        }
    }

    /// `CPDF_TextPage::ReverseTempTextBufs`
    fn reverse_temp_text_bufs(&mut self, index: usize) {
        if let Some(char_infos) = self.temp_char_list.get_mut(index..) {
            char_infos.reverse();
        }
        if let Some(text) = self.temp_text_buf.get_mut(index..) {
            text.reverse();
        }
    }

    /// `CPDF_TextPage::ProcessTransformedTextObjects`: the characters of a
    /// line.
    fn process_transformed_text_objects(&mut self) {
        for obj in std::mem::take(&mut self.text_objects) {
            let text_obj = &obj.text_obj;
            if text_obj.get_rect().width().abs() < SIZE_EPSILON {
                continue;
            }

            let form_matrix = obj.form_matrix;
            let pre_mkc = self.pre_marked_content(text_obj);
            if pre_mkc == MarkedContentState::Done {
                self.prev_text_obj = Some(text_obj.clone());
                self.prev_matrix = form_matrix;
                continue;
            }

            if self.prev_text_obj.is_some() {
                let generate = self.process_insert_object(text_obj, &form_matrix);
                if generate == GenerateCharacter::LineBreak {
                    self.curline_rect = *text_obj.get_rect();
                } else {
                    self.curline_rect.union(text_obj.get_rect());
                }

                if !self.process_generate_character(generate, text_obj, &form_matrix) {
                    continue;
                }
            } else {
                self.curline_rect = *text_obj.get_rect();
            }

            // Where the characters of this object begin. The text is as long
            // as the list.
            let orig_index = self.temp_char_list.len();
            let is_reversed = if pre_mkc == MarkedContentState::Delay {
                let is_reversed = self.process_marked_content(&obj);
                self.prev_text_obj = Some(text_obj.clone());
                self.prev_matrix = form_matrix;
                is_reversed
            } else {
                self.prev_text_obj = Some(text_obj.clone());
                self.prev_matrix = form_matrix;
                let matrix = text_obj.get_text_matrix() * form_matrix;
                self.process_text_object_items(text_obj, &form_matrix, &matrix)
            };
            if is_reversed {
                self.reverse_temp_text_bufs(orig_index);
            }
        }
    }

    /// `CPDF_TextPage::GetTextObjectWritingMode`
    fn get_text_object_writing_mode(&self, text_obj: &TextObject) -> TextOrientation {
        let char_count = text_obj.char_count();
        if char_count <= 1 {
            return self.textline_dir;
        }

        let text_matrix = text_obj.get_text_matrix();
        let first = text_matrix.transform(text_obj.get_char_info(0).origin);
        let last = text_matrix.transform(text_obj.get_char_info(char_count - 1).origin);

        const EPSILON: f32 = 0.0001;
        let dx = (last.x - first.x).abs();
        let dy = (last.y - first.y).abs();
        if dx <= EPSILON && dy <= EPSILON {
            return TextOrientation::Unknown;
        }

        const THRESHOLD: f32 = 0.0872;
        let mut v = VectorF::new(dx, dy);
        v.normalize();
        let is_under_threshold = v.x <= THRESHOLD;
        if v.y <= THRESHOLD {
            return if is_under_threshold {
                self.textline_dir
            } else {
                TextOrientation::Horizontal
            };
        }
        if is_under_threshold {
            TextOrientation::Vertical
        } else {
            self.textline_dir
        }
    }

    /// The end of the text: that of the line, or of what was before if the
    /// line is empty.
    fn current_text(&self) -> &[u32] {
        if self.temp_text_buf.is_empty() {
            &self.text_buf
        } else {
            &self.temp_text_buf
        }
    }

    /// `CPDF_TextPage::IsHyphen`: whether the text ends with a hyphen that
    /// divides a word, which goes on with `current_char`.
    fn is_hyphen(&self, current_char: u32) -> bool {
        let current_text = self.current_text();
        // The last character that is no space, or else the first one.
        let at = current_text.iter().rposition(|&c| c != SPACE).unwrap_or(0);
        if !current_text.get(at).copied().is_some_and(is_hyphen_code) {
            return false;
        }

        if let Some(&before) = at.checked_sub(1).and_then(|at| current_text.get(at))
            && wide::iswalpha(before)
            && wide::iswalnum(current_char)
        {
            return true;
        }

        self.get_prev_char_info().is_some_and(|prev_char_info| {
            matches!(
                prev_char_info.char_type,
                CharType::Piece | CharType::ActualText
            ) && is_hyphen_code(prev_char_info.unicode)
        })
    }

    /// `CPDF_TextPage::GetPrevCharInfo`
    fn get_prev_char_info(&self) -> Option<&CharInfo> {
        self.temp_char_list.last().or(self.char_list.last())
    }

    /// `CPDF_TextPage::ProcessInsertObject`: what goes between the text object
    /// before and this one.
    fn process_insert_object(
        &mut self,
        text_obj: &TextObjectHandle,
        form_matrix: &Matrix,
    ) -> GenerateCharacter {
        self.find_previous_text_object();
        let Some(prev_text_obj) = &self.prev_text_obj else {
            return GenerateCharacter::None;
        };
        let mut writing_mode = self.get_text_object_writing_mode(text_obj);
        if writing_mode == TextOrientation::Unknown {
            writing_mode = self.get_text_object_writing_mode(prev_text_obj);
        }

        let items = prev_text_obj.count_items();
        if items == 0 {
            return GenerateCharacter::None;
        }

        let prev_item = prev_text_obj.get_item_info(items - 1);
        let item = text_obj.get_item_info(0);
        let this_rect = text_obj.get_rect();
        let prev_rect = prev_text_obj.get_rect();
        let current_char = text_obj
            .font()
            .unicode_from_char_code_wide(item.char_code)
            .first()
            .copied()
            .unwrap_or(item.char_code);
        let line_break = || {
            if self.is_hyphen(current_char) {
                GenerateCharacter::Hyphen
            } else {
                GenerateCharacter::LineBreak
            }
        };
        let is_line_end = match writing_mode {
            TextOrientation::Horizontal => end_horizontal_line(this_rect, prev_rect),
            TextOrientation::Vertical => end_vertical_line(
                this_rect,
                prev_rect,
                &self.curline_rect,
                text_obj.get_font_size(),
                prev_text_obj.get_font_size(),
            ),
            TextOrientation::Unknown => false,
        };
        if is_line_end {
            return line_break();
        }

        let last_pos = prev_item.origin.x;
        let last_char_width = get_char_width(Some(prev_item.char_code), prev_text_obj.font());
        let last_width = (last_char_width as f32 * prev_text_obj.get_font_size() / 1000.0).abs();
        let this_char_width = get_char_width(Some(item.char_code), text_obj.font());
        let this_width = (this_char_width as f32 * text_obj.get_font_size() / 1000.0).abs();
        let mut threshold = std_max(last_width, this_width) / 4.0;

        let prev_matrix = prev_text_obj.get_text_matrix() * self.prev_matrix;
        let prev_matrix_inverse = prev_matrix.get_inverse();

        let pos = prev_matrix_inverse.transform(form_matrix.transform(text_obj.get_pos()));
        if last_width < this_width {
            threshold = prev_matrix_inverse.transform_distance(threshold);
        }

        let mut is_newline = false;
        if writing_mode == TextOrientation::Horizontal {
            let mut rect = *prev_rect;
            let rect_height = rect.height();
            rect.normalize();
            if (rect.is_empty() && rect_height > 5.0)
                || ((pos.y > threshold * 2.0 || pos.y < threshold * -3.0)
                    && (pos.y.abs() >= 1.0 || pos.y.abs() > pos.x.abs()))
            {
                is_newline = true;
                if items > 1 {
                    let first_item = prev_text_obj.get_item_info(0);
                    let m = prev_text_obj.get_text_matrix();
                    let display = &self.display_matrix;
                    if prev_item.origin.x > first_item.origin.x
                        && f64::from(display.a) > 0.9
                        && f64::from(display.b) < 0.1
                        && f64::from(display.c) < 0.1
                        && f64::from(display.d) < -0.9
                        && f64::from(m.b) < 0.1
                        && f64::from(m.c) < 0.1
                    {
                        let line_of =
                            |rect: &FloatRect| FloatRect::new(0.0, rect.bottom, 1000.0, rect.top);
                        if line_of(prev_rect).contains_point(text_obj.get_pos())
                            || line_of(this_rect).contains_point(prev_text_obj.get_pos())
                        {
                            is_newline = false;
                        }
                    }
                }
            }
        }
        if is_newline {
            return line_break();
        }

        if text_obj.char_count() == 1
            && is_hyphen_code(current_char)
            && self.is_hyphen(current_char)
        {
            return GenerateCharacter::Hyphen;
        }

        if current_char == SPACE {
            return GenerateCharacter::None;
        }

        let prev_str = prev_text_obj
            .font()
            .unicode_from_char_code_wide(prev_item.char_code);
        if prev_str.last() == Some(&SPACE) {
            return GenerateCharacter::None;
        }

        let matrix = text_obj.get_text_matrix() * *form_matrix;
        let mut threshold2 = last_char_width.max(this_char_width) as f32;
        threshold2 = normalize_threshold(threshold2, 400, 700, 800);
        if last_char_width >= this_char_width {
            threshold2 *= prev_text_obj.get_font_size().abs();
        } else {
            threshold2 *= text_obj.get_font_size().abs();
            threshold2 = matrix.transform_distance(threshold2);
            threshold2 = prev_matrix_inverse.transform_distance(threshold2);
        }
        threshold2 /= 1000.0;
        let threshold2_double = f64::from(threshold2);
        if (threshold2_double < 1.4881 && threshold2_double > 1.4879)
            || (threshold2_double < 1.39001 && threshold2_double > 1.38999)
        {
            threshold2 = (threshold2_double * 1.5) as f32;
        }
        if generate_space(pos, last_pos, this_width, last_width, threshold2) {
            GenerateCharacter::Space
        } else {
            GenerateCharacter::None
        }
    }

    /// `CPDF_TextPage::ProcessGenerateCharacter`: returns whether to go on
    /// with the text object.
    fn process_generate_character(
        &mut self,
        generate: GenerateCharacter,
        text_object: &TextObjectHandle,
        form_matrix: &Matrix,
    ) -> bool {
        match generate {
            GenerateCharacter::None => true,
            GenerateCharacter::Space => {
                self.append_generated_character(SPACE, form_matrix, true);
                true
            }
            GenerateCharacter::LineBreak => {
                self.close_temp_line();
                if !self.text_buf.is_empty() {
                    self.append_generated_character(0x0D, form_matrix, false);
                    self.append_generated_character(0x0A, form_matrix, false);
                }
                true
            }
            GenerateCharacter::Hyphen => {
                if text_object.char_count() == 1 {
                    let char_code = text_object.get_char_info(0).char_code;
                    let unicode = text_object.font().unicode_from_char_code_wide(char_code);
                    let current_char = unicode.first().copied().unwrap_or(char_code);
                    if is_hyphen_code(current_char) {
                        return false;
                    }
                }
                while self.temp_text_buf.last() == Some(&SPACE) {
                    self.temp_text_buf.pop();
                    self.temp_char_list.pop();
                }
                // PDFium relies on there being one. The hyphen is always in
                // the line, as what is before that ends with a line feed.
                if let (Some(char_info), Some(wc)) = (
                    self.temp_char_list.last_mut(),
                    self.temp_text_buf.last_mut(),
                ) {
                    char_info.char_type = CharType::Hyphen;
                    char_info.unicode = 0x2;
                    *wc = NO_CHARACTER;
                }
                true
            }
        }
    }

    /// `CPDF_TextPage::ProcessTextObjectItems`: the characters of a text
    /// object. Returns true if they are to be reversed, as they run from right
    /// to left with a matrix that mirrors them.
    fn process_text_object_items(
        &mut self,
        text_object: &TextObjectHandle,
        form_matrix: &Matrix,
        matrix: &Matrix,
    ) -> bool {
        let base_space = calculate_base_space(text_object, matrix)
            + calculate_base_space_adjustment(text_object, matrix);
        let font = text_object.font();
        let font_size_h = text_object.text_state().get_font_size_h();

        for i in 0_usize..text_object.count_items() {
            let item = text_object.get_item_info(i);
            let kerning = i
                .checked_sub(1)
                .and_then(|i| text_object.get_char_kernings().get(i))
                .copied()
                .unwrap_or(0.0);
            let mut spacing = 0.0_f32;
            if kerning != 0.0 && self.current_text().last().is_some_and(|&c| c != SPACE) {
                spacing = -font_size_h * kerning / 1000.0;
            }

            spacing -= base_space;

            if spacing != 0.0 && i > 0 {
                let threshold = calculate_space_threshold(font, font_size_h, item.char_code);
                if threshold != 0.0 && spacing >= threshold {
                    let origin = matrix.transform(item.origin);
                    self.temp_text_buf.push(SPACE);
                    self.temp_char_list.push(CharInfo::new(
                        CharType::Generated,
                        None,
                        SPACE,
                        origin,
                        FloatRect::new(origin.x, origin.y, origin.x, origin.y),
                        *form_matrix,
                        Some(text_object.clone()),
                    ));
                }
            }

            let mut unicode = font.unicode_from_char_code_wide(item.char_code);
            let mut char_type = CharType::Normal;
            if unicode.is_empty() && item.char_code != 0 {
                unicode.push(item.char_code);
                char_type = CharType::NotUnicode;
            }

            let rect = font.get_char_bbox(item.char_code);
            let font_size = text_object.get_font_size() / 1000.0;
            let mut char_box = FloatRect::new(
                rect.left as f32 * font_size + item.origin.x,
                rect.bottom as f32 * font_size + item.origin.y,
                rect.right as f32 * font_size + item.origin.x,
                rect.top as f32 * font_size + item.origin.y,
            );
            if (char_box.top - char_box.bottom).abs() < SIZE_EPSILON {
                char_box.top = char_box.bottom + font_size;
            }
            if (char_box.right - char_box.left).abs() < SIZE_EPSILON {
                char_box.right = char_box.left + text_object.get_char_width(item.char_code);
            }
            char_box = matrix.transform_rect(&char_box);

            let char_info = CharInfo::new(
                char_type,
                Some(item.char_code),
                0,
                matrix.transform(item.origin),
                char_box,
                *matrix,
                Some(text_object.clone()),
            );
            if unicode.is_empty() {
                self.temp_char_list.push(char_info);
                self.temp_text_buf.push(NO_CHARACTER);
                continue;
            }

            if !self.is_drawn_again(&char_info, text_object) {
                for c in unicode {
                    self.temp_text_buf
                        .push(if c != 0 { c } else { NO_CHARACTER });
                    self.temp_char_list.push(CharInfo {
                        unicode: c,
                        ..char_info.clone()
                    });
                }
            } else if i == 0 && self.temp_text_buf.last() == Some(&SPACE) {
                self.temp_text_buf.pop();
                self.temp_char_list.pop();
            }
        }
        // Tell the caller to reverse the temporary text buffers if RTL text
        // has a mirrored matrix (determinant < 0).
        (matrix.a * matrix.d - matrix.b * matrix.c) < 0.0 && is_right_to_left(text_object)
    }

    /// The part of `CPDF_TextPage::ProcessTextObjectItems` that looks for the
    /// same character in the same place among the last seven.
    fn is_drawn_again(&self, char_info: &CharInfo, text_object: &TextObjectHandle) -> bool {
        const TEXT_CHAR_RATIO_GAP_DELTA: f32 = 0.07;
        let threshold = char_info
            .matrix
            .transform_x_distance(TEXT_CHAR_RATIO_GAP_DELTA * text_object.get_font_size());
        self.temp_char_list.iter().rev().take(7).any(|candidate| {
            if candidate.char_code != char_info.char_code {
                return false;
            }
            let is_same_font = candidate
                .text_object
                .as_ref()
                .is_some_and(|object| Rc::ptr_eq(object.font(), text_object.font()));
            let diff = candidate.origin - char_info.origin;
            is_same_font && diff.x.abs() < threshold && diff.y.abs() < threshold
        })
    }

    /// `CPDF_TextPage::IsSameTextObject`
    fn is_same_text_object(
        &self,
        text_obj1: &TextObjectHandle,
        text_obj2: &TextObjectHandle,
    ) -> bool {
        let mut prev_obj_rect = *text_obj2.get_rect();
        let current_obj_rect = text_obj1.get_rect();
        if prev_obj_rect.is_empty() && current_obj_rect.is_empty() {
            let xdiff = (prev_obj_rect.left - current_obj_rect.left).abs();
            if let [.., char_info, _] = self.char_list.as_slice()
                && xdiff > char_info.char_box.width()
            {
                return false;
            }
        }
        if !prev_obj_rect.is_empty() || !current_obj_rect.is_empty() {
            prev_obj_rect.intersect(current_obj_rect);
            if prev_obj_rect.is_empty() {
                return false;
            }
            if (prev_obj_rect.width() - current_obj_rect.width()).abs()
                > current_obj_rect.width() / 2.0
            {
                return false;
            }
            if text_obj2.get_font_size() != text_obj1.get_font_size() {
                return false;
            }
        }

        if text_obj2.get_char_codes() != text_obj1.get_char_codes() {
            return false;
        }

        // If both objects have no items, consider them same.
        let Some(&last_char_code) = text_obj2.get_char_codes().last() else {
            return true;
        };

        let diff = text_obj1.get_pos() - text_obj2.get_pos();
        let font_size = text_obj2.get_font_size();
        let char_size = get_char_width(Some(last_char_code), text_obj2.font()) as f32;
        let max_pre_size = std_max(
            std_max(prev_obj_rect.height(), prev_obj_rect.width()),
            font_size,
        );
        f64::from(diff.x.abs()) <= 0.9 * f64::from(char_size) * f64::from(font_size) / 1000.0
            && diff.y.abs() <= max_pre_size / 8.0
    }

    /// `CPDF_TextPage::IsSameAsPreTextObject`: whether one of the last five
    /// text objects before this one is the same text in the same place.
    fn is_same_as_pre_text_object(
        &self,
        text_obj: &TextObjectHandle,
        obj_list: &[Rc<PageObject>],
        index: usize,
    ) -> bool {
        obj_list
            .iter()
            .take(index)
            .rev()
            .filter_map(TextObjectHandle::new)
            .take(5)
            .any(|other_obj| self.is_same_text_object(&other_obj, text_obj))
    }

    /// `CPDF_TextPage::GenerateCharInfo`: a character that stands after the
    /// last one and has no area.
    fn generate_char_info(&self, unicode: u32, form_matrix: &Matrix) -> Option<CharInfo> {
        let prev_char_info = self.get_prev_char_info()?;
        let text_object = prev_char_info.text_object.as_ref();
        let pre_width = text_object.map_or(0, |object| {
            get_char_width(prev_char_info.char_code, object.font())
        });

        let mut font_size = text_object.map_or(prev_char_info.char_box.height(), |object| {
            object.get_font_size()
        });
        if font_size == 0.0 {
            font_size = DEFAULT_FONT_SIZE;
        }

        let origin = PointF::new(
            prev_char_info.origin.x + pre_width as f32 * font_size / 1000.0,
            prev_char_info.origin.y,
        );
        Some(CharInfo::new(
            CharType::Generated,
            None,
            unicode,
            origin,
            FloatRect::new(origin.x, origin.y, origin.x, origin.y),
            *form_matrix,
            None,
        ))
    }
}

/// `isprint` in the C locale.
fn is_ascii_print(wc: u32) -> bool {
    (0x20..0x7F).contains(&wc)
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file; its embedder tests are in
    // tests/fpdf_text_embeddertest.rs.
    use super::*;

    #[test]
    fn matches_cxx_reference() {
        const REFERENCE: &str = include_str!("../data/normalization_cxx_reference.txt");
        let checksum = |words: &mut dyn Iterator<Item = u16>| {
            words
                .flat_map(u16::to_le_bytes)
                .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                    (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
                })
        };
        let table = |name: &str, table: Vec<u16>| {
            let count = table.len();
            format!("{name} {count} {:016x}", checksum(&mut table.into_iter()))
        };
        let expanded = NORMALIZATION_INDEX
            .iter()
            .flat_map(|&block| &NORMALIZATION_BLOCKS[usize::from(block) << 6..][..64])
            .copied()
            .collect();
        let normalized: Vec<Vec<u32>> = (0..0x20000).map(get_unicode_normalization).collect();
        let count: usize = normalized.iter().map(Vec::len).sum();
        let mut words = normalized.iter().flat_map(|chars| {
            std::iter::once(chars.len() as u16).chain(chars.iter().map(|&c| c as u16))
        });
        let lines = [
            table("kUnicodeDataNormalization", expanded),
            table("kUnicodeDataNormalizationMap1", NORMALIZATION_MAP1.to_vec()),
            table("kUnicodeDataNormalizationMap2", NORMALIZATION_MAP2.to_vec()),
            table("kUnicodeDataNormalizationMap3", NORMALIZATION_MAP3.to_vec()),
            table("kUnicodeDataNormalizationMap4", NORMALIZATION_MAP4.to_vec()),
            format!(
                "GetUnicodeNormalization {count} {:016x}",
                checksum(&mut words)
            ),
        ];
        assert_eq!(REFERENCE.lines().collect::<Vec<_>>(), lines);
    }

    #[test]
    fn normalization() {
        let normalize = |c: char| wide::to_string(&get_unicode_normalization(c.into()));
        assert_eq!(normalize('A'), "A");
        assert_eq!(normalize('\u{FB01}'), "fi");
        assert_eq!(normalize('\u{FB03}'), "ffi");
        assert_eq!(normalize('\u{FEFB}'), "\u{0644}\u{0627}");
        // Only 16 bits are looked at.
        assert_eq!(normalize('\u{1FB01}'), "fi");
        assert_eq!(normalize('\u{1F600}'), "\u{F600}");
    }

    #[test]
    fn mask() {
        let filled = |ranges: &[Range<i32>], start, end| {
            mask_percent_filled(&mut ranges.to_vec(), start, end)
        };
        assert_eq!(filled(&[], 5, 5), 0.0);
        assert_eq!(filled(&[0..2, 2..4], 0, 4), 1.0);
        assert_eq!(filled(&[6..8, 0..2, 1..3, 1..2], 0, 8), 5.0 / 8.0);
        assert_eq!(filled(&[0..i32::MAX, 5..9], 0, i32::MAX), 1.0);
    }

    fn char_info(unicode: u32, char_code: Option<u32>) -> CharInfo {
        CharInfo::new(
            CharType::Normal,
            char_code,
            unicode,
            PointF::new(0.0, 0.0),
            FloatRect::default(),
            Matrix::IDENTITY,
            None,
        )
    }

    /// The text of the characters that are normal, and the characters.
    fn text_page(unicodes: &[u32]) -> TextPage {
        let char_list: Vec<_> = unicodes
            .iter()
            .map(|&unicode| char_info(unicode, Some(0)))
            .collect();
        TextPage {
            char_indices: Rc::new(CharIndices::new(&char_list)),
            text_buf: char_list
                .iter()
                .filter(|info| is_normal_character(info))
                .map(|info| info.unicode)
                .collect(),
            char_list,
        }
    }

    #[test]
    fn indices() {
        // a and b with control characters around them.
        let page = text_page(&[2, 3, 0x61, 0x61, 2, 0x62, 0, 0]);
        let of_text: Vec<_> = (0..4).map(|i| page.char_index_from_text_index(i)).collect();
        assert_eq!(of_text, [Some(2), Some(3), Some(5), None]);
        let of_chars: Vec<_> = (0..9).map(|i| page.text_index_from_char_index(i)).collect();
        assert_eq!(
            of_chars,
            [
                None,
                None,
                Some(0),
                Some(1),
                None,
                Some(2),
                None,
                None,
                None
            ]
        );
        assert_eq!(page.char_indices.char_index_from_text_index(-1), 1);
        assert_eq!(page.char_indices.text_index_from_char_index(-1), -1);

        assert_eq!(page.get_all_page_text(), "aab");
        // The count is that after the control characters at the start.
        assert_eq!(page.get_page_text(0, 3), "aa");
        assert_eq!(page.get_page_text(3, 2), "a");
        assert_eq!(page.get_page_text(4, 1), "b");
        assert_eq!(page.get_page_text(6, 2), "");
        assert_eq!(page.get_page_text(8, 2), "");
        assert_eq!(page.get_page_text(3, 0), "");
        assert_eq!(page.get_page_text(3, usize::MAX), "ab");
        assert_eq!(text_page(&[]).get_all_page_text(), "");
        assert_eq!(text_page(&[2, 2]).get_all_page_text(), "");
    }
}
