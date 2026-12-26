// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpvt_variabletext.cpp, cpvt_section.cpp,
// cpvt_wordinfo.h, cpvt_wordplace.h, cpvt_word.h, cpvt_line.h,
// core/fxcrt/cfx_bidi_resolver.cpp

//! `CPVT_VariableText`: sets text in a rectangle, for the appearances that
//! are generated: line breaks, alignment, the size that fits, one box per
//! character, and text from right to left.
//!
//! A "word" is a character here, as in PDFium.
//!
//! Left out is what only the filling of forms needs: the editing of the
//! text, the search for the place at a point, and the charset of a
//! character, which nothing reads. PDFium orders text from right to left
//! with ICU, this port with the unicode-bidi crate; both follow the Unicode
//! Bidirectional Algorithm.

use fxcrt::system::fxsys_is_float_bigger;
use fxcrt::{FloatRect, PointF};
use unicode_bidi::Level;
use unicode_bidi::utf16::BidiInfo;

const FONT_SCALE: f32 = 0.001;

const FONT_SIZE_STEPS: [u8; 25] = [
    4, 6, 8, 9, 10, 12, 14, 18, 20, 25, 30, 35, 40, 45, 50, 55, 60, 70, 80, 90, 100, 110, 120, 130,
    144,
];

/// `std::max`, which keeps the first argument if either is NaN.
fn std_max(a: f32, b: f32) -> f32 {
    if a < b { b } else { a }
}

/// `std::min`, which keeps the first argument if either is NaN.
fn std_min(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}

/// `CPVT_VariableText::Provider`: the measures of the fonts, which have
/// numbers here.
pub trait Provider {
    /// `GetCharWidth`
    fn get_char_width(&self, font_index: i32, word: u16) -> i32;
    /// `GetTypeAscent`
    fn get_type_ascent(&self, font_index: i32) -> i32;
    /// `GetTypeDescent`
    fn get_type_descent(&self, font_index: i32) -> i32;
    /// `GetWordFontIndex`: the font that has a character, -1 for none.
    fn get_word_font_index(&self, word: u16) -> i32;
    /// `GetDefaultFontIndex`
    fn get_default_font_index(&self) -> i32 {
        0
    }
}

/// `CPVT_VariableText::Alignment`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Alignment {
    #[default]
    Left,
    Center,
    Right,
}

impl Alignment {
    /// `CPVT_VariableText::ToAlignment`: from a /Q.
    pub fn from_int(align: i32) -> Self {
        match align {
            1 => Alignment::Center,
            2 => Alignment::Right,
            _ => Alignment::Left,
        }
    }
}

/// `CPVT_WordPlace`: a character: its section (paragraph), its line in the
/// section and its number in the section. The number is -1 for the start of
/// a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct WordPlace {
    pub section: i32,
    pub line: i32,
    pub word: i32,
}

impl WordPlace {
    /// The place that `CPVT_WordPlace()` makes, which is nowhere.
    pub const NONE: WordPlace = WordPlace::new(-1, -1, -1);

    const fn new(section: i32, line: i32, word: i32) -> Self {
        WordPlace {
            section,
            line,
            word,
        }
    }

    /// Whether `LineCmp` is 0.
    pub fn is_same_line(&self, other: &WordPlace) -> bool {
        self.section == other.section && self.line == other.line
    }
}

/// `CPVT_Word`: a character where it was set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Word {
    pub word: u16,
    pub location: PointF,
    pub width: f32,
    pub font_index: i32,
    pub font_size: f32,
    pub is_rtl: bool,
}

/// `CPVT_FloatRect`: a rectangle whose y goes down.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Area {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Area {
    fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Area {
            left,
            top,
            right,
            bottom,
        }
    }

    fn width(&self) -> f32 {
        self.right - self.left
    }

    fn height(&self) -> f32 {
        if self.top > self.bottom {
            self.top - self.bottom
        } else {
            self.bottom - self.top
        }
    }
}

/// `CPVT_WordInfo`
#[derive(Debug, Clone, Copy)]
struct WordInfo {
    word: u16,
    x: f32,
    y: f32,
    tail: f32,
    font_index: i32,
    is_rtl: bool,
}

/// `CPVT_LineInfo`: a line has the characters `begin..=end`, which are -1
/// for an empty one.
#[derive(Debug, Clone, Copy)]
struct LineInfo {
    begin: i32,
    end: i32,
    x: f32,
    y: f32,
    width: f32,
    ascent: f32,
    descent: f32,
}

impl Default for LineInfo {
    fn default() -> Self {
        LineInfo {
            begin: -1,
            end: -1,
            x: 0.0,
            y: 0.0,
            width: 0.0,
            ascent: 0.0,
            descent: 0.0,
        }
    }
}

const SPECIAL_CHARS: [u8; 128] = [
    0x00, 0x0C, 0x08, 0x0C, 0x08, 0x00, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x08, 0x08, 0x00, 0x10, 0x00, 0x00, 0x28, 0x0C, 0x08, 0x00, 0x00, 0x28, 0x28, 0x28, 0x28,
    0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x08, 0x08, 0x00, 0x00, 0x00, 0x08,
    0x00, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x0C, 0x00, 0x08, 0x00, 0x00,
    0x00, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x0C, 0x00, 0x08, 0x00, 0x00,
];

fn is_latin(word: u16) -> bool {
    if word <= 0x007F {
        return SPECIAL_CHARS[usize::from(word)] & 0x01 != 0;
    }
    matches!(word,
        0x00C0..=0x024F
        | 0x1E00..=0x1EFF
        | 0x2C60..=0x2C7F
        | 0xA720..=0xA7FF
        | 0xFF21..=0xFF3A
        | 0xFF41..=0xFF5A)
}

fn is_digit(word: u16) -> bool {
    matches!(word, 0x0030..=0x0039)
}

/// `IsCJK`, without the characters that do not fit into 16 bits.
fn is_cjk(word: u16) -> bool {
    matches!(word,
        0x1100..=0x11FF
        | 0x2E80..=0x2FFF
        | 0x3040..=0x9FBF
        | 0xAC00..=0xD7AF
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0x3005 | 0x3006 | 0x3021..=0x3029 | 0x3031..=0x3035
        | 0xFF66..=0xFF9D)
}

fn is_punctuation(word: u16) -> bool {
    if word <= 0x007F {
        return SPECIAL_CHARS[usize::from(word)] & 0x08 != 0;
    }
    matches!(word,
        0x0082 | 0x0084 | 0x0085 | 0x0091..=0x0094 | 0x0096 | 0x00B4 | 0x00B8
        | 0x2010..=0x2013 | 0x2018..=0x201F | 0x2032..=0x2037 | 0x203C..=0x203E | 0x2044
        | 0x3001..=0x3003 | 0x3005 | 0x3009..=0x3011 | 0x3014..=0x301B | 0x301D..=0x301F
        | 0xFE50..=0xFE5E | 0xFE63
        | 0xFF01 | 0xFF02 | 0xFF07..=0xFF09 | 0xFF0C | 0xFF0E | 0xFF0F | 0xFF1A | 0xFF1B
        | 0xFF1F | 0xFF3B | 0xFF3D | 0xFF40 | 0xFF5B..=0xFF5D | 0xFF61..=0xFF65
        | 0xFF9E | 0xFF9F)
}

fn is_connective_symbol(word: u16) -> bool {
    word <= 0x007F && SPECIAL_CHARS[usize::from(word)] & 0x20 != 0
}

fn is_open_style_punctuation(word: u16) -> bool {
    if word <= 0x007F {
        return SPECIAL_CHARS[usize::from(word)] & 0x04 != 0;
    }
    matches!(
        word,
        0x300A
            | 0x300C
            | 0x300E
            | 0x3010
            | 0x3014
            | 0x3016
            | 0x3018
            | 0x301A
            | 0xFF08
            | 0xFF3B
            | 0xFF5B
            | 0xFF62
    )
}

fn is_currency_symbol(word: u16) -> bool {
    matches!(word,
        0x0024 | 0x0080 | 0x00A2..=0x00A5 | 0x20A0..=0x20CF | 0xFE69 | 0xFF04 | 0xFFE0 | 0xFFE1
        | 0xFFE5 | 0xFFE6)
}

fn is_prefix_symbol(word: u16) -> bool {
    is_currency_symbol(word) || word == 0x2116
}

fn is_space(word: u16) -> bool {
    word == 0x0020 || word == 0x3000
}

/// `NeedDivision`: whether a line may end between two characters.
fn need_division(prev_word: u16, cur_word: u16) -> bool {
    if (is_latin(prev_word) || is_digit(prev_word)) && (is_latin(cur_word) || is_digit(cur_word)) {
        return false;
    }
    if is_space(cur_word) || is_punctuation(cur_word) {
        return false;
    }
    if is_connective_symbol(prev_word) || is_connective_symbol(cur_word) {
        return false;
    }
    if is_space(prev_word) || is_punctuation(prev_word) {
        return true;
    }
    if is_prefix_symbol(prev_word) {
        return false;
    }
    is_prefix_symbol(cur_word) || is_cjk(cur_word) || is_cjk(prev_word)
}

/// `CFX_BidiResolver`: what is written from right to left in a paragraph.
struct BidiResolver<'text> {
    /// `None` if there is nothing.
    info: Option<BidiInfo<'text>>,
}

impl<'text> BidiResolver<'text> {
    /// `level` is that of the paragraph; `None` takes it from the text.
    fn new(text: &'text [u16], level: Option<Level>) -> Self {
        let info = BidiInfo::new(text, level);
        BidiResolver {
            info: info.has_rtl().then_some(info),
        }
    }

    /// `GetVisualRunsForLine`: the parts of a line from left to right:
    /// start, length and whether it is written from right to left.
    ///
    /// Where that gives none, PDFium goes on with the line as one run from
    /// left to right, which is done here already.
    fn get_visual_runs_for_line(&self, start: usize, length: usize) -> Vec<(usize, usize, bool)> {
        let line = start..start + length;
        self.info
            .as_ref()
            .and_then(|info| {
                // Paragraph separators can be in the text. ICU refuses a
                // line that is not in one paragraph.
                let paragraph = info
                    .paragraphs
                    .iter()
                    .find(|paragraph| paragraph.range.contains(&line.start))?;
                if line.end > paragraph.range.end {
                    return None;
                }
                let (levels, runs) = info.visual_runs(paragraph, line.clone());
                // ICU has one run if there is one direction.
                let is_rtl = levels[line.start].is_rtl();
                if levels[line.clone()]
                    .iter()
                    .all(|level| level.is_rtl() == is_rtl)
                {
                    return Some(vec![(start, length, is_rtl)]);
                }
                let runs = runs.into_iter().map(|run| {
                    // Space at the end of a line has the direction of the
                    // paragraph, and is placed like that. But ICU says that
                    // it is written from right to left if it would be so
                    // within the line.
                    let is_end = run.end == line.end && run.start > line.start;
                    let is_rtl =
                        levels[run.start].is_rtl() || is_end && info.levels[run.start].is_rtl();
                    (run.start, run.len(), is_rtl)
                });
                Some(runs.collect())
            })
            .unwrap_or_else(|| vec![(start, length, false)])
    }
}

/// The settings of a `CPVT_VariableText`, which its sections need too.
struct Settings<'a> {
    provider: &'a dyn Provider,
    multi_line: bool,
    limit_width: bool,
    auto_font_size: bool,
    text_direction: Option<Level>,
    sub_word: u16,
    limit_char: i32,
    char_array: i32,
    alignment: Alignment,
    font_size: f32,
    plate_rect: FloatRect,
}

impl Settings<'_> {
    fn get_plate_width(&self) -> f32 {
        self.plate_rect.right - self.plate_rect.left
    }

    fn get_plate_height(&self) -> f32 {
        self.plate_rect.top - self.plate_rect.bottom
    }

    /// `GetWordWidth`
    fn get_word_width(&self, word: &WordInfo, font_size: f32) -> f32 {
        let shown = if self.sub_word != 0 {
            self.sub_word
        } else {
            word.word
        };
        let width = self.provider.get_char_width(word.font_index, shown);
        width as f32 * font_size * FONT_SCALE + word.tail
    }

    /// `GetFontAscent`
    fn get_font_ascent(&self, font_index: i32, font_size: f32) -> f32 {
        self.provider.get_type_ascent(font_index) as f32 * font_size * FONT_SCALE
    }

    /// `GetFontDescent`
    fn get_font_descent(&self, font_index: i32, font_size: f32) -> f32 {
        self.provider.get_type_descent(font_index) as f32 * font_size * FONT_SCALE
    }
}

/// `CPVT_Section`: a paragraph. The leading between lines and the indent,
/// which PDFium has but keeps at 0, are left out.
#[derive(Default)]
struct Section {
    rect: Area,
    lines: Vec<LineInfo>,
    words: Vec<WordInfo>,
}

impl Section {
    /// `GetBeginWordPlace` of the section with this number.
    fn get_begin_word_place(&self, section: i32) -> WordPlace {
        if self.lines.is_empty() {
            return WordPlace::new(section, -1, -1);
        }
        WordPlace::new(section, 0, -1)
    }

    /// `GetEndWordPlace`
    fn get_end_word_place(&self, section: i32) -> WordPlace {
        match self.lines.last() {
            None => WordPlace::new(section, -1, -1),
            Some(line) => WordPlace::new(section, self.lines.len() as i32 - 1, line.end),
        }
    }

    fn get_line(&self, index: i32) -> Option<&LineInfo> {
        self.lines.get(usize::try_from(index).ok()?)
    }

    fn get_word(&self, index: i32) -> Option<&WordInfo> {
        self.words.get(usize::try_from(index).ok()?)
    }

    /// `GetNextWordPlace`
    fn get_next_word_place(&self, place: &WordPlace) -> WordPlace {
        if place.line < 0 {
            return self.get_begin_word_place(place.section);
        }
        let Some(line) = self.get_line(place.line) else {
            return self.get_end_word_place(place.section);
        };
        if place.word < line.end {
            let word = (place.word + 1).max(line.begin);
            return WordPlace { word, ..*place };
        }
        if self.get_line(place.line + 1).is_none() {
            return *place;
        }
        WordPlace::new(place.section, place.line + 1, -1)
    }

    /// `Rearrange`
    fn rearrange(&mut self, vt: &Settings<'_>) -> Area {
        if vt.char_array > 0 {
            return self.rearrange_char_array(vt);
        }
        self.lines.clear();
        let rect = self.split_lines(vt, true, vt.font_size);
        self.output_lines(vt, &rect)
    }

    /// `RearrangeCharArray`: each character in the middle of its box.
    fn rearrange_char_array(&mut self, vt: &Settings<'_>) -> Area {
        let Some(line) = self.lines.first_mut() else {
            return Area::default();
        };

        let node_width = vt.get_plate_width() / vt.char_array as f32;
        let default_font = vt.provider.get_default_font_index();
        let mut line_ascent = vt.get_font_ascent(default_font, vt.font_size);
        let mut line_descent = vt.get_font_descent(default_font, vt.font_size);
        let mut x = 0.0;
        let y = line_ascent;
        let count = self.words.len() as i32;
        let start = match vt.alignment {
            Alignment::Left => 0,
            Alignment::Center => (vt.char_array - count) / 2,
            Alignment::Right => vt.char_array - count,
        };
        line.x = match vt.alignment {
            Alignment::Left => node_width * 0.5,
            _ => node_width * start as f32 - node_width * 0.5,
        };
        for w in 0..self.words.len() {
            if w as i32 >= vt.char_array {
                break;
            }

            let mut next_width = 0.0;
            if let Some(next_word) = self.words.get_mut(w + 1) {
                next_word.tail = 0.0;
                next_width = vt.get_word_width(next_word, vt.font_size);
            }
            let word = &mut self.words[w];
            word.tail = 0.0;
            let word_width = vt.get_word_width(word, vt.font_size);
            let word_ascent = vt.get_font_ascent(word.font_index, vt.font_size);
            let word_descent = vt.get_font_descent(word.font_index, vt.font_size);
            x = (f64::from(node_width) * (f64::from(w as i32 + start) + 0.5)
                - f64::from(word_width * 0.5)) as f32;
            word.x = x;
            word.y = y;
            if w == 0 {
                line.x = x;
            }
            if w as i32 != count - 1 {
                let tail = node_width - (word_width + next_width) * 0.5;
                word.tail = if tail > 0.0 { tail } else { 0.0 };
            }
            x += word_width;
            line_ascent = std_max(line_ascent, word_ascent);
            line_descent = std_min(line_descent, word_descent);
        }
        line.begin = 0;
        line.end = count - 1;
        line.y = y;
        line.width = x - line.x;
        line.ascent = line_ascent;
        line.descent = line_descent;
        Area::new(0.0, 0.0, x, y - line_descent)
    }

    /// `SplitLines`: breaks the text into lines, which it keeps if
    /// `typeset`, and gives the size of the text.
    fn split_lines(&mut self, vt: &Settings<'_>, typeset: bool, font_size: f32) -> Area {
        if self.words.is_empty() {
            let default_font = vt.provider.get_default_font_index();
            let ascent = vt.get_font_ascent(default_font, font_size);
            let descent = vt.get_font_descent(default_font, font_size);
            if typeset {
                self.lines.push(LineInfo {
                    ascent,
                    descent,
                    ..LineInfo::default()
                });
            }
            return Area::new(0.0, 0.0, 0.0, ascent - descent);
        }

        let mut line_head = 0;
        let mut max_x = 0.0;
        let mut max_y = 0.0;
        // The width, ascent and descent of the line, and what they were at
        // the last place where it can end.
        let mut line = (0.0, 0.0, 0.0);
        let mut backup = line;
        let mut word_start_pos = 0;
        let mut full_word = false;
        let mut line_full_word_index = 0;
        let mut char_index = 0;
        let typeset_width = std_max(vt.get_plate_width(), 0.0);
        let total_words = self.words.len();
        let mut opened = false;

        let lines = &mut self.lines;
        let mut end_line = |head: usize, end: usize, line: (f32, f32, f32)| {
            if typeset {
                lines.push(LineInfo {
                    begin: head as i32,
                    end: end as i32 - 1,
                    width: line.0,
                    ascent: line.1,
                    descent: line.2,
                    ..LineInfo::default()
                });
            }
            max_y += line.1;
            max_y -= line.2;
            max_x = std_max(line.0, max_x);
        };

        let mut i = 0;
        while i < total_words {
            let word = &self.words[i];
            let old_word = self.words[i.saturating_sub(1)].word;
            line.1 = std_max(line.1, vt.get_font_ascent(word.font_index, font_size));
            line.2 = std_min(line.2, vt.get_font_descent(word.font_index, font_size));
            let word_width = vt.get_word_width(word, font_size);

            if !opened {
                if is_open_style_punctuation(word.word) {
                    opened = true;
                    full_word = true;
                } else if need_division(old_word, word.word) {
                    full_word = true;
                }
            } else if !is_space(word.word) && !is_open_style_punctuation(word.word) {
                opened = false;
            }
            if full_word {
                full_word = false;
                if char_index > 0 {
                    line_full_word_index += 1;
                }
                word_start_pos = i;
                backup = line;
            }
            char_index += 1;

            if vt.limit_width && typeset_width > 0.0 && line.0 + word_width > typeset_width {
                if line_full_word_index > 0 {
                    i = word_start_pos;
                    line = backup;
                }
                if char_index == 1 {
                    line.0 = word_width;
                    i += 1;
                }
                end_line(line_head, i, line);
                line_head = i;
                line = (0.0, 0.0, 0.0);
                char_index = 0;
                line_full_word_index = 0;
                full_word = false;
            } else {
                line.0 += word_width;
                i += 1;
            }
        }
        if line_head < total_words {
            end_line(line_head, total_words, line);
        }
        Area::new(0.0, 0.0, max_x, max_y)
    }

    /// `OutputLines`: puts the lines and their characters into their
    /// places.
    fn output_lines(&mut self, vt: &Settings<'_>, rect: &Area) -> Area {
        let typeset_width = std_max(vt.get_plate_width(), 0.0);
        let get_alignment_offset = |line_width: f32| match vt.alignment {
            Alignment::Left => 0.0,
            Alignment::Center => (typeset_width - line_width) * 0.5,
            Alignment::Right => typeset_width - line_width,
        };
        let min_x = get_alignment_offset(rect.width());
        let max_x = min_x + rect.width();
        let min_y = 0.0;
        let max_y = rect.height();

        let text: Vec<u16> = self.words.iter().map(|word| word.word).collect();
        let bidi_resolver = BidiResolver::new(&text, vt.text_direction);

        let mut pos_y = 0.0;
        for line in &mut self.lines {
            let mut pos_x = get_alignment_offset(line.width);
            pos_y += line.ascent;
            line.x = pos_x - min_x;
            line.y = pos_y - min_y;
            if line.begin >= 0 {
                let start = line.begin as usize;
                let length = (line.end - line.begin + 1) as usize;
                let mut position_word = |word: &mut WordInfo, is_rtl: bool| {
                    word.is_rtl = is_rtl;
                    word.x = pos_x - min_x;
                    word.y = pos_y - min_y;
                    pos_x += vt.get_word_width(word, vt.font_size);
                };
                for (start, length, is_rtl) in bidi_resolver.get_visual_runs_for_line(start, length)
                {
                    let words = self.words[start..start + length].iter_mut();
                    if is_rtl {
                        words.rev().for_each(|word| position_word(word, true));
                    } else {
                        words.for_each(|word| position_word(word, false));
                    }
                }
            }
            pos_y -= line.descent;
        }
        Area::new(min_x, min_y, max_x, max_y)
    }
}

/// `CPVT_VariableText`
///
/// After the settings come [`set_text`](Self::set_text) and
/// [`rearrange_all`](Self::rearrange_all), in this order.
pub struct VariableText<'a> {
    settings: Settings<'a>,
    /// There is always one at least.
    sections: Vec<Section>,
    content_rect: Area,
}

impl<'a> VariableText<'a> {
    pub fn new(provider: &'a dyn Provider) -> Self {
        VariableText {
            settings: Settings {
                provider,
                multi_line: false,
                limit_width: false,
                auto_font_size: false,
                text_direction: None,
                sub_word: 0,
                limit_char: 0,
                char_array: 0,
                alignment: Alignment::Left,
                font_size: 0.0,
                plate_rect: FloatRect::default(),
            },
            // `Initialize`
            sections: vec![Section {
                lines: vec![LineInfo::default()],
                ..Section::default()
            }],
            content_rect: Area::default(),
        }
    }

    /// `SetPlateRect`: where the text goes.
    pub fn set_plate_rect(&mut self, rect: FloatRect) {
        self.settings.plate_rect = rect;
    }

    /// `SetAlignment`
    pub fn set_alignment(&mut self, alignment: Alignment) {
        self.settings.alignment = alignment;
    }

    /// `SetPasswordChar`: is shown for each character.
    pub fn set_password_char(&mut self, sub_word: u16) {
        self.settings.sub_word = sub_word;
    }

    /// `SetLimitChar`: how long the text can be, if above 0.
    pub fn set_limit_char(&mut self, limit_char: i32) {
        self.settings.limit_char = limit_char;
    }

    /// `SetCharArray`: the number of boxes for one character each, if
    /// above 0.
    pub fn set_char_array(&mut self, char_array: i32) {
        self.settings.char_array = char_array;
    }

    /// `SetMultiLine`: line breaks in the text are followed.
    pub fn set_multi_line(&mut self, multi_line: bool) {
        self.settings.multi_line = multi_line;
    }

    /// `SetAutoReturn`: lines that are too long are broken.
    pub fn set_auto_return(&mut self, auto_return: bool) {
        self.settings.limit_width = auto_return;
    }

    /// `SetFontSize`
    pub fn set_font_size(&mut self, font_size: f32) {
        self.settings.font_size = font_size;
    }

    /// `SetAutoFontSize`: the size is the largest that fits.
    pub fn set_auto_font_size(&mut self, auto_font_size: bool) {
        self.settings.auto_font_size = auto_font_size;
    }

    /// `SetText`. Of a character that needs more, only the lower 16 bits
    /// are taken, as in PDFium.
    pub fn set_text(&mut self, text: &str) {
        let settings = &self.settings;
        let limits = [settings.limit_char, settings.char_array];
        self.sections.truncate(1);
        self.sections[0].words.clear();
        self.sections[0].rect = Area::default();

        let mut words = text.chars().map(|c| u32::from(c) as u16).peekable();
        let mut char_count = 0;
        while let Some(mut word) = words.next() {
            if limits.iter().any(|&limit| limit > 0 && char_count >= limit) {
                break;
            }
            if word == 0x0D || word == 0x0A {
                if settings.multi_line {
                    let other = if word == 0x0D { 0x0A } else { 0x0D };
                    words.next_if_eq(&other);
                    self.sections.push(Section::default());
                }
            } else {
                if word == 0x09 {
                    word = 0x20;
                }
                // `InsertWord`
                let font_index = if settings.sub_word > 0 {
                    settings.provider.get_default_font_index()
                } else {
                    settings.provider.get_word_font_index(word)
                };
                if let Some(section) = self.sections.last_mut() {
                    section.words.push(WordInfo {
                        word,
                        x: 0.0,
                        y: 0.0,
                        tail: 0.0,
                        font_index,
                        is_rtl: false,
                    });
                }
            }
            char_count = i32::saturating_add(char_count, 1);
        }
    }

    /// `RearrangeAll`
    pub fn rearrange_all(&mut self) {
        if self.settings.auto_font_size {
            self.settings.font_size = self.get_auto_font_size();
        }
        self.content_rect = self.rearrange_sections();
    }

    /// `GetAutoFontSize`
    fn get_auto_font_size(&mut self) -> f32 {
        if self.settings.get_plate_width() <= 0.0 {
            return 0.0;
        }

        let sizes = if self.settings.multi_line {
            &FONT_SIZE_STEPS[..FONT_SIZE_STEPS.len() / 4]
        } else {
            &FONT_SIZE_STEPS[..]
        };
        // `std::lower_bound`, step by step: a larger size need not take
        // more room where lines are broken.
        let mut first = 0;
        let mut length = sizes.len();
        while length > 0 {
            let half = length / 2;
            if self.is_bigger(f32::from(sizes[first + half])) {
                length = half;
            } else {
                first += half + 1;
                length -= half + 1;
            }
        }
        f32::from(sizes[first.saturating_sub(1)])
    }

    /// `IsBigger`: whether the text does not fit in a size.
    fn is_bigger(&mut self, font_size: f32) -> bool {
        let mut total_width = 0.0;
        let mut total_height = 0.0;
        for section in &mut self.sections {
            // `GetSectionSize`
            let size = section.split_lines(&self.settings, false, font_size);
            total_width = std_max(size.width(), total_width);
            total_height += size.height();
            if fxsys_is_float_bigger(total_width, self.settings.get_plate_width())
                || fxsys_is_float_bigger(total_height, self.settings.get_plate_height())
            {
                return true;
            }
        }
        false
    }

    /// `RearrangeSections`
    fn rearrange_sections(&mut self) -> Area {
        let mut pos_y = 0.0;
        let mut ret: Option<Area> = None;
        for section in &mut self.sections {
            let mut rect = section.rearrange(&self.settings);
            rect.top += pos_y;
            rect.bottom += pos_y;
            section.rect = rect;
            ret = Some(match ret {
                None => rect,
                Some(ret) => Area::new(
                    std_min(rect.left, ret.left),
                    std_min(rect.top, ret.top),
                    std_max(rect.right, ret.right),
                    std_max(rect.bottom, ret.bottom),
                ),
            });
            pos_y += rect.height();
        }
        ret.unwrap_or_default()
    }

    /// `GetContentRect`: the rectangle around the text.
    pub fn get_content_rect(&self) -> FloatRect {
        let left_top = self.in_to_out(self.content_rect.left, self.content_rect.top);
        let right_bottom = self.in_to_out(self.content_rect.right, self.content_rect.bottom);
        FloatRect::new(left_top.x, right_bottom.y, right_bottom.x, left_top.y)
    }

    /// `InToOut`
    fn in_to_out(&self, x: f32, y: f32) -> PointF {
        let plate_rect = &self.settings.plate_rect;
        PointF::new(x + plate_rect.left, plate_rect.top - y)
    }

    fn get_section(&self, section: i32) -> Option<&Section> {
        self.sections.get(usize::try_from(section).ok()?)
    }

    /// `GetBeginWordPlace`
    pub fn get_begin_word_place(&self) -> WordPlace {
        WordPlace::new(0, 0, -1)
    }

    /// `Iterator::NextWord`: the place after `place`, `None` at the end. A
    /// line begins with a place that has no character.
    pub fn next_word(&self, place: &WordPlace) -> Option<WordPlace> {
        let last = self.sections.len() as i32 - 1;
        let end = self.get_section(last)?.get_end_word_place(last);
        if *place == end {
            return None;
        }

        // `GetNextWordPlace`
        let section = self.get_section(place.section)?;
        if *place < section.get_end_word_place(place.section) {
            return Some(section.get_next_word_place(place));
        }
        let next = place.section + 1;
        Some(
            self.get_section(next)
                .map_or(end, |section| section.get_begin_word_place(next)),
        )
    }

    /// `Iterator::GetWord`
    pub fn get_word(&self, place: &WordPlace) -> Option<Word> {
        let section = self.get_section(place.section)?;
        section.get_line(place.line)?;
        let info = section.get_word(place.word)?;
        Some(Word {
            word: info.word,
            location: self.in_to_out(info.x + section.rect.left, info.y + section.rect.top),
            width: self.settings.get_word_width(info, self.settings.font_size),
            font_index: info.font_index,
            font_size: self.settings.font_size,
            is_rtl: info.is_rtl,
        })
    }

    /// The point of the line that `Iterator::GetLine` gives.
    pub fn get_line_point(&self, place: &WordPlace) -> Option<PointF> {
        let section = self.get_section(place.section)?;
        let line = section.get_line(place.line)?;
        Some(self.in_to_out(line.x + section.rect.left, line.y + section.rect.top))
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfdoc/cpvt_variabletext_unittest.cpp,
    // cpvt_section_unittest.cpp, cpvt_stub_provider.cpp
    //
    // The tests of `ClearWords` are not here, as the editing of text is
    // not ported. Where PDFium's tests ask for the caret of a character,
    // these ask for its place.

    use super::*;

    const HEBREW_ALEF: u16 = 0x05D0;
    const HEBREW_BET: u16 = 0x05D1;
    const HEBREW_GIMEL: u16 = 0x05D2;
    const SPACE: u16 = 0x20;
    const A: u16 = 0x41;
    const B: u16 = 0x42;
    const C: u16 = 0x43;

    struct StubProvider;

    impl Provider for StubProvider {
        fn get_char_width(&self, _font_index: i32, _word: u16) -> i32 {
            10
        }
        fn get_type_ascent(&self, _font_index: i32) -> i32 {
            10
        }
        fn get_type_descent(&self, _font_index: i32) -> i32 {
            -2
        }
        fn get_word_font_index(&self, _word: u16) -> i32 {
            0
        }
    }

    fn variable_text(width: f32, height: f32) -> VariableText<'static> {
        let mut vt = VariableText::new(&StubProvider);
        vt.set_plate_rect(FloatRect::new(0.0, 0.0, width, height));
        vt.set_font_size(10.0);
        vt
    }

    fn section_with_text(text: &[u16]) -> Section {
        let words = text.iter().map(|&word| WordInfo {
            word,
            x: 0.0,
            y: 0.0,
            tail: 0.0,
            font_index: 0,
            is_rtl: false,
        });
        Section {
            words: words.collect(),
            ..Section::default()
        }
    }

    fn xs(section: &Section) -> Vec<f32> {
        section.words.iter().map(|word| word.x).collect()
    }

    /// The characters of the text and where they are.
    fn words(vt: &VariableText<'_>) -> Vec<Word> {
        let mut words = Vec::new();
        let mut place = vt.get_begin_word_place();
        while let Some(next) = vt.next_word(&place) {
            words.extend(vt.get_word(&next));
            place = next;
        }
        words
    }

    fn text_of(words: &[Word]) -> String {
        String::from_utf16_lossy(&words.iter().map(|word| word.word).collect::<Vec<_>>())
    }

    #[track_caller]
    fn assert_near(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-5,
            "{actual} is not {expected}"
        );
    }

    #[test]
    fn cpvt_variable_text_test_ltr_text_layout() {
        let mut vt = variable_text(100.0, 100.0);
        vt.set_text("hello");
        vt.rearrange_all();

        let words = words(&vt);
        assert_eq!(text_of(&words), "hello");
        for (index, word) in words.iter().enumerate() {
            assert!(!word.is_rtl);
            assert_near(word.location.x, 0.1 * index as f32);
            assert_near(word.width, 0.1);
        }
    }

    #[test]
    fn cpvt_variable_text_test_rtl_text_layout() {
        let mut vt = variable_text(100.0, 100.0);
        // Shalom in Hebrew. Logically ordered but should be displayed from
        // right to left.
        let shalom = "\u{05E9}\u{05DC}\u{05D5}\u{05DD}";
        vt.set_text(shalom);
        vt.rearrange_all();

        let words = words(&vt);
        assert_eq!(text_of(&words), shalom);
        for (index, word) in words.iter().enumerate() {
            assert!(word.is_rtl);
            assert_near(word.location.x, 0.1 * (3 - index) as f32);
        }
    }

    // `GetLineCaretX`, as far as it is where the line begins
    #[test]
    fn cpvt_variable_text_test_alignment_of_empty_text() {
        let mut vt = variable_text(100.0, 100.0);
        for (alignment, x) in [(0, 0.0), (1, 50.0), (2, 100.0), (3, 0.0)] {
            vt.set_alignment(Alignment::from_int(alignment));
            vt.set_text("");
            vt.rearrange_all();
            let first = vt.get_begin_word_place();
            assert_eq!(vt.get_line_point(&first).map(|point| point.x), Some(x));
            assert_eq!(vt.next_word(&first), None);
        }
    }

    #[test]
    fn cpvt_section_test_output_lines() {
        let english_and_hebrew = [A, SPACE, B, SPACE, C, SPACE, HEBREW_ALEF, SPACE, HEBREW_BET];
        let hebrew_and_english = [
            HEBREW_ALEF,
            SPACE,
            HEBREW_BET,
            SPACE,
            HEBREW_GIMEL,
            SPACE,
            A,
            SPACE,
            B,
        ];
        let english_and_hebrew_ltr = [0, 1, 2, 3, 4, 5, 8, 7, 6];
        let english_and_hebrew_rtl = [8, 7, 6, 5, 0, 1, 2, 3, 4];
        let hebrew_and_english_rtl = [6, 7, 8, 5, 4, 3, 2, 1, 0];
        let hebrew_and_english_ltr = [4, 3, 2, 1, 0, 5, 6, 7, 8];
        let (ltr, rtl) = (Some(Level::ltr()), Some(Level::rtl()));
        for (text, direction, visual_order) in [
            (english_and_hebrew, None, english_and_hebrew_ltr),
            (english_and_hebrew, ltr, english_and_hebrew_ltr),
            (english_and_hebrew, rtl, english_and_hebrew_rtl),
            (hebrew_and_english, None, hebrew_and_english_rtl),
            (hebrew_and_english, ltr, hebrew_and_english_ltr),
            (hebrew_and_english, rtl, hebrew_and_english_rtl),
        ] {
            let mut vt = variable_text(1000.0, 1000.0);
            vt.settings.text_direction = direction;
            let mut section = section_with_text(&text);
            section.rearrange(&vt.settings);
            let x = xs(&section);
            assert!(
                visual_order.is_sorted_by(|&a, &b| x[a] < x[b]),
                "{direction:?} {x:?}"
            );
        }
    }

    #[test]
    fn cpvt_section_test_output_lines_multiline_english_and_hebrew() {
        // Narrow width to force word wrap
        let mut vt = variable_text(0.45, 1000.0);
        vt.set_auto_return(true);
        let mut section =
            section_with_text(&[A, SPACE, B, SPACE, C, SPACE, HEBREW_ALEF, SPACE, HEBREW_BET]);
        section.rearrange(&vt.settings);

        // "A B ", "C H1 " and "H2". The direction of the paragraph is that
        // of its first strong character, also for the lines after the
        // first.
        let ends: Vec<_> = section.lines.iter().map(|line| line.end).collect();
        assert_eq!(ends, [3, 7, 8]);
        let x = xs(&section);
        assert!(x[..4].is_sorted_by(|a, b| a < b));
        assert!(x[4..8].is_sorted_by(|a, b| a < b));
        // As with ICU: a space between Hebrew letters is said to be from
        // right to left even where the line ends.
        let is_rtl: Vec<_> = section.words.iter().map(|word| word.is_rtl).collect();
        assert_eq!(
            is_rtl,
            [false, false, false, false, false, false, true, true, true]
        );
    }

    #[test]
    fn cpvt_section_test_output_lines_empty_section() {
        let vt = variable_text(1000.0, 1000.0);
        let mut section = Section::default();
        let rect = section.rearrange(&vt.settings);

        // The height of the line is from the measures of the font.
        assert_near(rect.height(), 0.12);
        assert!(section.words.is_empty());
        assert_eq!(section.lines.len(), 1);
        assert_eq!(section.lines[0].begin, -1);
        assert_eq!(section.lines[0].end, -1);
        assert_eq!(section.lines[0].width, 0.0);
    }

    #[test]
    fn cpvt_section_test_output_lines_paragraph_separator() {
        let vt = variable_text(1000.0, 1000.0);
        // 0x001D (Group Separator) ends a paragraph for the algorithm, and
        // ICU gives no runs then. The order is that of the text.
        for text in [[0x001D, 0x1D1D], [0x001D, HEBREW_ALEF]] {
            let mut section = section_with_text(&text);
            section.rearrange(&vt.settings);
            let x = xs(&section);
            assert!(x[0] < x[1]);
        }
    }

    #[test]
    fn cpvt_section_test_output_lines_multiline_currency_symbol() {
        let mut vt = variable_text(0.35, 1000.0);
        vt.set_auto_return(true);
        // The dollar and the euro as 0x0080 stay with the digit.
        for currency in [0x0024, 0x0080] {
            let mut section = section_with_text(&[A, SPACE, currency, 0x0031]);
            section.rearrange(&vt.settings);
            let lines: Vec<_> = section
                .lines
                .iter()
                .map(|line| (line.begin, line.end))
                .collect();
            assert_eq!(lines, [(0, 1), (2, 3)]);
        }
    }

    #[test]
    fn line_breaks_and_limits() {
        let mut vt = variable_text(1000.0, 1000.0);
        let lines = |vt: &mut VariableText<'_>, text: &str| {
            vt.set_text(text);
            vt.rearrange_all();
            let mut ys: Vec<_> = words(vt).iter().map(|word| word.location.y).collect();
            ys.dedup();
            (text_of(&words(vt)), ys.len())
        };
        // Without `set_multi_line` line breaks are left out.
        assert_eq!(lines(&mut vt, "a\r\nb\tc"), ("ab c".into(), 1));
        vt.set_multi_line(true);
        assert_eq!(lines(&mut vt, "a\r\nb\n\rc\rd\ne"), ("abcde".into(), 5));
        vt.set_limit_char(3);
        assert_eq!(lines(&mut vt, "abcde"), ("abc".into(), 1));
        // A line break counts.
        assert_eq!(lines(&mut vt, "a\nbcde"), ("ab".into(), 2));
    }

    #[test]
    fn one_box_per_character() {
        let mut vt = variable_text(100.0, 100.0);
        vt.set_char_array(4);
        for (alignment, first_box) in [
            (Alignment::Left, 0.0),
            (Alignment::Center, 1.0),
            (Alignment::Right, 2.0),
        ] {
            vt.set_alignment(alignment);
            vt.set_text("ab");
            vt.rearrange_all();
            let words = words(&vt);
            assert_near(words[0].location.x, 25.0 * first_box + 12.45);
            assert_near(words[1].location.x, 25.0 * first_box + 37.45);
        }
        vt.set_text("abcdef");
        vt.rearrange_all();
        assert_eq!(text_of(&words(&vt)), "abcd");
    }

    #[test]
    fn auto_font_size() {
        // A character has 0.01 and a line 0.012 of the size.
        for (multi_line, width, height, size) in [
            (false, 100.0, 100.0, 144.0),
            (false, 1.0, 100.0, 20.0),
            (false, 100.0, 0.125, 10.0),
            (false, 0.001, 0.001, 4.0),
            (true, 100.0, 100.0, 12.0),
            (false, 0.0, 100.0, 0.0),
        ] {
            let mut vt = variable_text(width, height);
            vt.set_multi_line(multi_line);
            vt.set_auto_font_size(true);
            vt.set_text("abcde");
            vt.rearrange_all();
            assert_eq!(vt.settings.font_size, size, "{width} {height}");
        }
    }

    #[test]
    fn odd_numbers_do_not_panic() {
        for value in [f32::NAN, f32::INFINITY, -1.0, f32::MAX, f32::MIN] {
            for char_array in [0, -1, 3, i32::MAX] {
                for alignment in 0..3 {
                    let mut vt = variable_text(value, value);
                    vt.set_font_size(value);
                    vt.set_multi_line(true);
                    vt.set_auto_return(true);
                    vt.set_char_array(char_array);
                    vt.set_alignment(Alignment::from_int(alignment));
                    vt.set_auto_font_size(alignment == 1);
                    vt.set_text("ab c\n\u{05D0}\u{1F600}");
                    vt.rearrange_all();
                    vt.get_content_rect();
                    words(&vt);
                }
            }
        }
    }
}
