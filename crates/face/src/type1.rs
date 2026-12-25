// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port: a reader for Type 1 fonts, written from Adobe's "Type 1 Font
// Format" (the font dictionary, eexec and charstring encryption), Technical
// Note #5040 (the PFB container) and #5015 (multiple master fonts). Which
// definitions win, how numbers are rounded and how a design is turned into
// a weight vector follow FreeType, since that is what PDFium is written
// against.

//! Type 1 fonts: PFA and PFB, with multiple master designs.

use crate::charstring::{CharstringSource, GlyphProgramResult, run_charstring};
use crate::fixed::{div_fix, fixed_to_int, mul_div, mul_fix, round_fix};
use crate::outline::{FixedMatrix, Vector};
use crate::pstables::standard_encoding_name;

/// The most designs of a multiple master font (`T1_MAX_MM_DESIGNS`).
const MAX_MM_DESIGNS: usize = 16;
/// The most axes (`T1_MAX_MM_AXIS`).
const MAX_MM_AXIS: usize = 4;
/// The most points of the design map of an axis (`T1_MAX_MM_MAP_POINTS`).
const MAX_MM_MAP_POINTS: usize = 20;
/// The highest subroutine number kept.
const MAX_SUBRS: usize = 1 << 16;
/// The most glyphs read.
const MAX_GLYPHS: usize = 1 << 16;

fn is_ps_space(c: u8) -> bool {
    matches!(c, b' ' | b'\r' | b'\n' | b'\t' | 0x0C | 0)
}

fn is_ps_special(c: u8) -> bool {
    matches!(c, b'/' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'%')
}

fn is_ps_delim(c: u8) -> bool {
    is_ps_space(c) || is_ps_special(c)
}

/// `PS_Parser`: a cursor over PostScript text.
#[derive(Clone, Copy)]
struct Parser<'a> {
    d: &'a [u8],
    pos: usize,
    limit: usize,
    /// `parser->error`: a token that cannot stand where it does.
    error: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TokenType {
    Any,
    String,
    Array,
    Key,
}

#[derive(Clone, Copy, Debug)]
struct Token {
    kind: TokenType,
    start: usize,
    limit: usize,
}

// The names are FreeType's (`T1_ToInt`, `T1_ToToken`, ...): they read at the
// cursor and move it.
#[allow(clippy::wrong_self_convention)]
impl<'a> Parser<'a> {
    fn new(d: &'a [u8]) -> Self {
        Self { d, pos: 0, limit: d.len(), error: false }
    }

    fn sub(&self, start: usize, limit: usize) -> Parser<'a> {
        let limit = limit.min(self.d.len());
        Parser { d: self.d, pos: start.min(limit), limit, error: false }
    }

    fn peek(&self) -> Option<u8> {
        if self.pos < self.limit { self.d.get(self.pos).copied() } else { None }
    }

    fn at(&self, i: usize) -> Option<u8> {
        if i < self.limit { self.d.get(i).copied() } else { None }
    }

    /// `skip_spaces`: whitespace and comments.
    fn skip_spaces(&mut self) {
        while let Some(c) = self.peek() {
            if !is_ps_space(c) {
                if c == b'%' {
                    // A comment goes to the end of the line.
                    while let Some(c) = self.peek() {
                        if c == b'\r' || c == b'\n' {
                            break;
                        }
                        self.pos += 1;
                    }
                } else {
                    break;
                }
            } else {
                self.pos += 1;
            }
        }
    }

    /// `skip_literal_string`: `(...)` with nesting and escapes.
    fn skip_literal_string(&mut self) -> bool {
        let mut embed = 0u32;
        let mut cur = self.pos;
        let mut ok = false;
        while cur < self.limit {
            let c = self.d[cur];
            cur += 1;
            if c == b'\\' {
                // An escaped character: a backslash followed by one
                // character or by up to three octal digits.
                if cur == self.limit {
                    break;
                }
                match self.d[cur] {
                    b'n' | b'r' | b't' | b'b' | b'f' | b'\\' | b'(' | b')' => cur += 1,
                    _ => {
                        for _ in 0..3 {
                            if cur < self.limit && (b'0'..=b'7').contains(&self.d[cur]) {
                                cur += 1;
                            } else {
                                break;
                            }
                        }
                    }
                }
            } else if c == b'(' {
                embed += 1;
            } else if c == b')' {
                embed = embed.saturating_sub(1);
                if embed == 0 {
                    ok = true;
                    break;
                }
            }
        }
        self.pos = cur;
        ok
    }

    /// `skip_string`: `<...>` of hexadecimal digits.
    fn skip_string(&mut self) -> bool {
        let mut cur = self.pos + 1;
        while cur < self.limit {
            // Whitespace and comments may stand between the digits.
            let mut p = self.sub(cur, self.limit);
            p.skip_spaces();
            cur = p.pos;
            if cur >= self.limit {
                break;
            }
            if !self.d[cur].is_ascii_hexdigit() {
                break;
            }
            cur += 1;
        }
        let ok = cur < self.limit && self.d[cur] == b'>';
        if ok {
            cur += 1;
        }
        self.pos = cur;
        ok
    }

    /// `skip_procedure`: `{...}` with nesting, strings and comments.
    fn skip_procedure(&mut self) -> bool {
        let mut embed = 0u32;
        let mut cur = self.pos;
        let mut ok = false;
        while cur < self.limit {
            match self.d[cur] {
                b'{' => embed += 1,
                b'}' => {
                    embed = embed.saturating_sub(1);
                    if embed == 0 {
                        cur += 1;
                        ok = true;
                        break;
                    }
                }
                b'(' => {
                    let mut p = self.sub(cur, self.limit);
                    if !p.skip_literal_string() {
                        self.pos = p.pos;
                        return false;
                    }
                    // FreeType does not look at the character after a
                    // string.
                    cur = p.pos;
                }
                b'<' => {
                    let mut p = self.sub(cur, self.limit);
                    if !p.skip_string() {
                        self.pos = (p.pos + 1).min(self.limit);
                        return false;
                    }
                    cur = p.pos;
                }
                b'%' => {
                    while cur < self.limit && self.d[cur] != b'\r' && self.d[cur] != b'\n' {
                        cur += 1;
                    }
                    continue;
                }
                _ => {}
            }
            cur += 1;
        }
        self.pos = cur.min(self.limit);
        ok
    }

    /// `ps_parser_skip_PS_token`. Sets `error` where a token cannot start;
    /// the cursor then stays where it is.
    fn skip_token(&mut self) {
        // A delimiter that cannot start a token is an error only where no
        // space comes before it.
        let start = self.pos;
        self.skip_spaces();
        self.error = false;
        let Some(c) = self.peek() else {
            return;
        };
        let mut ok = true;
        match c {
            b'[' | b']' => self.pos += 1,
            b'{' => ok = self.skip_procedure(),
            b'(' => ok = self.skip_literal_string(),
            b'<' => {
                if self.at(self.pos + 1) == Some(b'<') {
                    self.pos += 2;
                } else {
                    ok = self.skip_string();
                }
            }
            b'>' => {
                self.pos += 1;
                if self.peek() == Some(b'>') {
                    self.pos += 1;
                } else {
                    ok = false;
                }
            }
            _ => {
                if c == b'/' {
                    self.pos += 1;
                }
                while let Some(c) = self.peek() {
                    if is_ps_delim(c) {
                        break;
                    }
                    self.pos += 1;
                }
            }
        }
        if self.pos > self.limit {
            self.pos = self.limit;
        }
        // An error of a token before this one is forgotten.
        self.error = !ok || (self.pos < self.limit && self.pos == start);
    }

    /// `ps_parser_to_token`.
    fn to_token(&mut self) -> Option<Token> {
        self.skip_spaces();
        let start = self.pos;
        let c = self.peek()?;
        let mut limit = None;
        let kind;
        match c {
            b'(' => {
                kind = TokenType::String;
                if self.skip_literal_string() {
                    limit = Some(self.pos);
                }
            }
            b'{' => {
                kind = TokenType::Array;
                if self.skip_procedure() {
                    limit = Some(self.pos);
                }
            }
            b'[' => {
                kind = TokenType::Array;
                let mut embed = 1;
                self.pos += 1;
                self.skip_spaces();
                while self.pos < self.limit && !self.error {
                    let c = self.d[self.pos];
                    if c == b'[' {
                        embed += 1;
                    } else if c == b']' {
                        embed -= 1;
                        if embed <= 0 {
                            self.pos += 1;
                            limit = Some(self.pos);
                            break;
                        }
                    }
                    self.skip_token();
                    self.skip_spaces();
                }
            }
            _ => {
                kind = if c == b'/' { TokenType::Key } else { TokenType::Any };
                self.skip_token();
                if !self.error {
                    limit = Some(self.pos);
                }
            }
        }
        let limit = limit?;
        Some(Token { kind, start, limit })
    }

    /// `ps_parser_to_token_array`: the tokens inside the array that comes
    /// next. `None` if there is no array.
    fn to_token_array(&mut self, max_tokens: usize) -> Option<(Vec<Token>, usize)> {
        let master = self.to_token()?;
        if master.kind != TokenType::Array {
            return None;
        }
        // Without the outermost delimiters.
        let mut inner = self.sub(master.start + 1, master.limit.saturating_sub(1));
        let mut tokens = Vec::new();
        let mut count = 0usize;
        while inner.pos < inner.limit {
            let Some(token) = inner.to_token() else {
                break;
            };
            if tokens.len() < max_tokens {
                tokens.push(token);
            }
            count += 1;
            if count > 4096 {
                break;
            }
        }
        Some((tokens, count))
    }

    /// `PS_Conv_Strtol`.
    fn strtol(&mut self, base: i64) -> i64 {
        if self.pos >= self.limit || !(2..=36).contains(&base) {
            return 0;
        }
        let start = self.pos;
        let mut p = self.pos;
        let mut sign = false;
        if self.d[p] == b'-' || self.d[p] == b'+' {
            sign = self.d[p] == b'-';
            p += 1;
            if p == self.limit {
                return 0;
            }
            // Only a single sign is allowed.
            if self.d[p] == b'-' || self.d[p] == b'+' {
                return 0;
            }
        }
        let num_limit = 0x7FFF_FFFFi64;
        let c_limit = num_limit % base;
        let num_limit = num_limit / base;
        let mut num = 0i64;
        let mut have_overflow = false;
        let digits_start = p;
        while p < self.limit {
            let ch = self.d[p];
            if is_ps_space(ch) || ch >= 0x80 {
                break;
            }
            let c = match ch {
                b'0'..=b'9' => i64::from(ch - b'0'),
                b'a'..=b'z' => i64::from(ch - b'a') + 10,
                b'A'..=b'Z' => i64::from(ch - b'A') + 10,
                _ => -1,
            };
            if c < 0 || c >= base {
                break;
            }
            if num > num_limit || (num == num_limit && c > c_limit) {
                have_overflow = true;
            } else {
                num = num * base + c;
            }
            p += 1;
        }
        if p == digits_start {
            self.pos = start;
            return 0;
        }
        self.pos = p;
        if have_overflow {
            num = 0x7FFF_FFFF;
        }
        if sign { -num } else { num }
    }

    /// `PS_Conv_ToInt`: an integer, with an optional radix as in `16#FF`.
    fn to_int_raw(&mut self) -> i64 {
        let start = self.pos;
        let mut num = self.strtol(10);
        if self.pos == start {
            return 0;
        }
        if self.peek() == Some(b'#') {
            self.pos += 1;
            let p = self.pos;
            num = self.strtol(num);
            if self.pos == p {
                self.pos = start;
                return 0;
            }
        }
        num
    }

    /// `T1_ToInt`.
    fn to_int(&mut self) -> i64 {
        self.skip_spaces();
        self.to_int_raw()
    }

    /// `PS_Conv_ToFixed`: a number as 16.16, times ten to the `power_ten`.
    fn to_fixed_raw(&mut self, mut power_ten: i64) -> i64 {
        let start = self.pos;
        if self.pos >= self.limit {
            return 0;
        }
        let mut sign = false;
        if self.d[self.pos] == b'-' || self.d[self.pos] == b'+' {
            sign = self.d[self.pos] == b'-';
            self.pos += 1;
            if self.pos == self.limit {
                self.pos = start;
                return 0;
            }
            if self.d[self.pos] == b'-' || self.d[self.pos] == b'+' {
                self.pos = start;
                return 0;
            }
        }

        let mut integral = 0i64;
        let mut decimal = 0i64;
        let mut divider = 1i64;
        let mut have_overflow = false;
        let mut have_underflow = false;

        // The integer part.
        if self.peek() != Some(b'.') {
            let p = self.pos;
            integral = self.to_int_raw();
            if self.pos == p {
                self.pos = start;
                return 0;
            }
            if integral > 0x7FFF {
                have_overflow = true;
            } else {
                integral <<= 16;
            }
        }

        // The decimal part.
        if self.peek() == Some(b'.') {
            self.pos += 1;
            while let Some(c) = self.peek() {
                if !c.is_ascii_digit() {
                    break;
                }
                if divider < 0xCCC_CCCC && decimal < 0xCCC_CCCC {
                    decimal = decimal * 10 + i64::from(c - b'0');
                    divider *= 10;
                }
                self.pos += 1;
            }
        }

        // The exponent, if any.
        if self.pos + 1 < self.limit && matches!(self.d[self.pos], b'e' | b'E') {
            self.pos += 1;
            let p = self.pos;
            let exponent = self.to_int_raw();
            if self.pos == p {
                self.pos = start;
                return 0;
            }
            // Arbitrarily limit the exponent.
            if exponent > 1000 {
                have_overflow = true;
            } else if exponent < -1000 {
                have_underflow = true;
            } else {
                power_ten += exponent;
            }
        }

        if integral == 0 && decimal == 0 {
            return 0;
        }
        let finish = |v: i64| if sign { -v } else { v };
        if have_overflow {
            return finish(0x7FFF_FFFF);
        }
        if have_underflow {
            return 0;
        }

        while power_ten > 0 {
            if integral >= 0xCCC_CCCC {
                return finish(0x7FFF_FFFF);
            }
            integral *= 10;
            if decimal >= 0xCCC_CCCC {
                if divider == 1 {
                    return finish(0x7FFF_FFFF);
                }
                divider /= 10;
            } else {
                decimal *= 10;
            }
            power_ten -= 1;
        }
        while power_ten < 0 {
            integral /= 10;
            if divider < 0xCCC_CCCC {
                divider *= 10;
            } else {
                decimal /= 10;
            }
            if integral == 0 && decimal == 0 {
                return 0;
            }
            power_ten += 1;
        }
        if decimal != 0 {
            integral += div_fix(decimal, divider);
        }
        finish(integral)
    }

    /// `T1_ToFixed`.
    fn to_fixed(&mut self, power_ten: i64) -> i64 {
        self.skip_spaces();
        self.to_fixed_raw(power_ten)
    }

    /// `ps_tofixedarray`: numbers in `[...]` or `{...}`, or one number.
    /// `None` where something that is not a number stands among them.
    fn to_fixed_array(&mut self, max_values: usize, power_ten: i64) -> Option<Vec<i64>> {
        let mut values = Vec::new();
        let Some(c) = self.peek() else {
            return Some(values);
        };
        let ender = match c {
            b'[' => Some(b']'),
            b'{' => Some(b'}'),
            _ => None,
        };
        if ender.is_some() {
            self.pos += 1;
        }
        while self.pos < self.limit {
            self.skip_spaces();
            let Some(c) = self.peek() else {
                break;
            };
            if Some(c) == ender {
                self.pos += 1;
                break;
            }
            let old = self.pos;
            if values.len() >= max_values {
                break;
            }
            let v = self.to_fixed_raw(power_ten);
            if self.pos == old {
                return None;
            }
            values.push(v);
            if ender.is_none() {
                break;
            }
        }
        Some(values)
    }

    /// `IS_PS_TOKEN`: the word `token` stands at the cursor.
    fn is_token(&self, token: &[u8]) -> bool {
        let end = self.pos + token.len();
        if end > self.limit || &self.d[self.pos..end] != token {
            return false;
        }
        end == self.limit || is_ps_delim(self.d[end])
    }
}

/// `psaux->t1_decrypt`: the cipher of eexec (key 55665) and of charstrings
/// (key 4330).
fn t1_decrypt(buffer: &mut [u8], mut seed: u16) {
    for b in buffer {
        let plain = *b ^ (seed >> 8) as u8;
        seed = (u16::from(*b).wrapping_add(seed)).wrapping_mul(52845).wrapping_add(22719);
        *b = plain;
    }
}

/// How the font says which glyph a code stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EncodingType {
    None,
    Array,
    Standard,
    IsoLatin1,
    Expert,
}

/// The design map of one axis: design coordinates to normalized ones.
#[derive(Clone, Debug, Default)]
pub(crate) struct DesignMap {
    pub design_points: Vec<i64>,
    /// 16.16.
    pub blend_points: Vec<i64>,
}

/// `PS_Blend`: what makes a Type 1 font a multiple master font.
#[derive(Clone, Debug, Default)]
pub(crate) struct Blend {
    pub num_designs: usize,
    pub num_axis: usize,
    pub axis_names: Vec<Vec<u8>>,
    /// Where each design lies on each axis, 16.16.
    pub design_pos: Vec<Vec<i64>>,
    pub design_map: Vec<DesignMap>,
    /// The weight vector of the font file, 16.16.
    pub default_weight_vector: Vec<i32>,
    has_weight_vector: bool,
    /// `/FontBBox` of the `/Blend` dictionary: xMin, yMin, xMax, yMax of
    /// every design, 16.16.
    pub bboxes: Vec<[i64; 4]>,
    /// Entries of `/Private` of the `/Blend` dictionary: for every value of
    /// an entry, what it is in every design (16.16).
    pub privates: Vec<(Vec<u8>, Vec<Vec<i64>>)>,
}

/// A Type 1 font program.
#[derive(Clone, Debug)]
pub(crate) struct Type1Font {
    pub font_name: Option<Vec<u8>>,
    pub full_name: Option<Vec<u8>>,
    pub family_name: Option<Vec<u8>>,
    pub weight: Option<Vec<u8>>,
    /// `/ItalicAngle`, its integer part.
    pub italic_angle: i64,
    pub is_fixed_pitch: bool,
    pub underline_position: i16,
    pub underline_thickness: u16,
    /// `/FSType` of FontInfo.
    pub fs_type: Option<u16>,
    /// xMin, yMin, xMax, yMax: 16.16, rounded to integers.
    pub font_bbox: [i64; 4],
    pub font_matrix: FixedMatrix,
    pub font_offset: Vector,
    /// From the FontMatrix where it is not the usual one; else 0.
    pub units_per_em: u16,
    pub encoding_type: EncodingType,
    /// For an encoding array: the glyph of each code.
    pub encoding_char_index: Vec<u16>,
    pub encoding_code_first: u32,
    pub encoding_code_last: u32,
    len_iv: i64,
    /// Decrypted subroutines and charstrings.
    pool: Vec<u8>,
    subrs: Vec<Option<(u32, u32)>>,
    charstrings: Vec<(u32, u32)>,
    pub glyph_names: Vec<Vec<u8>>,
    pub blend: Option<Blend>,
    pub len_buildchar: usize,
}

/// `T1_LoaderRec`: what is known only while the font is read.
#[derive(Default)]
struct Loader {
    private_seen: bool,
    fontdir_after_private: bool,
    encoding_names: Vec<Option<Vec<u8>>>,
    subrs_done: bool,
    charstrings_done: bool,
    /// The top-level `/FontBBox` was read after the blend was set up.
    blend: Blend,
    blend_allocated: bool,
}

fn token_bytes<'a>(d: &'a [u8], t: &Token) -> &'a [u8] {
    d.get(t.start..t.limit).unwrap_or(&[])
}

/// A string or a name, taken as it is written: no escapes. Anything else
/// is an error.
fn parse_string(parser: &mut Parser) -> Option<Vec<u8>> {
    let d = parser.d;
    let s = parser.to_token().and_then(|t| match t.kind {
        TokenType::Key => d.get(t.start + 1..t.limit),
        TokenType::String => d.get(t.start + 1..t.limit - 1),
        _ => None,
    });
    parser.error = s.is_none();
    s.map(<[u8]>::to_vec)
}

/// The value of an entry that has one value in a font without a blend.
/// Anything but an array is taken for one.
fn parse_scalar(parser: &mut Parser) -> Option<Token> {
    let token = parser.to_token().filter(|t| t.kind != TokenType::Array);
    parser.error = token.is_none();
    token
}

impl Type1Font {
    fn empty() -> Self {
        Self {
            font_name: None,
            full_name: None,
            family_name: None,
            weight: None,
            italic_angle: 0,
            is_fixed_pitch: false,
            underline_position: 0,
            underline_thickness: 0,
            fs_type: None,
            font_bbox: [0; 4],
            // A font that does not say how it is scaled has empty glyphs.
            font_matrix: FixedMatrix { xx: 0, yx: 0, xy: 0, yy: 0 },
            font_offset: Vector::default(),
            units_per_em: 0,
            encoding_type: EncodingType::None,
            encoding_char_index: Vec::new(),
            encoding_code_first: 0,
            encoding_code_last: 0,
            len_iv: 4,
            pool: Vec::new(),
            subrs: Vec::new(),
            charstrings: Vec::new(),
            glyph_names: Vec::new(),
            blend: None,
            len_buildchar: 0,
        }
    }

    /// `T1_Open_Face`: reads a PFA or PFB file. `None` where it is not a
    /// Type 1 font or has no glyphs.
    pub(crate) fn parse(data: &[u8]) -> Option<Type1Font> {
        // The base dictionary: the first segment of a PFB file, the whole of
        // anything else.
        let (in_pfb, base) = match read_pfb_tag(data, 0) {
            Some((0x8001, size, pos)) => (true, data.get(pos..pos.checked_add(size)?)?),
            _ => (false, data),
        };
        // It must begin with `%!PS-AdobeFont' or `%!FontType'.
        if base.len() <= 16 || !(base.starts_with(b"%!PS-AdobeFont") || base.starts_with(b"%!FontType")) {
            return None;
        }

        let mut font = Type1Font::empty();
        let mut loader = Loader::default();
        font.parse_dict(&mut loader, base)?;

        let private = get_private_dict(data, in_pfb, base)?;
        font.parse_dict(&mut loader, &private)?;

        // Multiple master fonts with intermediate designs are not handled:
        // the number of designs must be two to the number of axes. A font
        // that lacks one of the tables is an ordinary font.
        if loader.blend_allocated {
            let b = &loader.blend;
            let complete = b.num_designs != 0
                && b.num_axis != 0
                && b.num_designs == 1usize << b.num_axis
                && b.has_weight_vector
                && b.design_pos.len() == b.num_designs
                && b.design_map.len() == b.num_axis
                && b.design_map.iter().all(|m| !m.design_points.is_empty());
            if complete {
                font.blend = Some(std::mem::take(&mut loader.blend));
            }
        }
        if font.blend.is_none() {
            font.len_buildchar = 0;
        }

        if font.charstrings.is_empty() {
            return None;
        }

        // The encoding array names glyphs; find them.
        if font.encoding_type == EncodingType::Array {
            let mut max_char = 0u32;
            font.encoding_char_index = vec![0; loader.encoding_names.len()];
            for (charcode, name) in loader.encoding_names.iter().enumerate() {
                let Some(name) = name else {
                    continue;
                };
                if let Some(idx) = font.glyph_names.iter().position(|g| g == name) {
                    font.encoding_char_index[charcode] = idx as u16;
                    // Only glyphs other than .notdef count as encoded.
                    if name != b".notdef" && charcode as u32 >= max_char {
                        max_char = charcode as u32 + 1;
                    }
                }
            }
            font.encoding_code_first = 0;
            font.encoding_code_last = max_char;
        }
        Some(font)
    }

    /// `parse_dict`: walks the tokens of a dictionary and reads the entries
    /// it knows. `None` for an error FreeType does not open the font with.
    /// What it calls "ignored" errors leave `parser.error` unset.
    fn parse_dict(&mut self, loader: &mut Loader, d: &[u8]) -> Option<()> {
        let mut parser = Parser::new(d);
        parser.skip_spaces();
        let mut have_integer = false;
        let mut start_binary = 0usize;

        while parser.pos < parser.limit {
            let cur = parser.pos;
            let c = d[cur];

            if parser.is_token(b"eexec") || parser.is_token(b"closefile") {
                break;
            } else if parser.is_token(b"FontDirectory") {
                // In a synthetic font the base font starts after a
                // `FontDirectory' that follows a Private dictionary.
                if loader.private_seen {
                    loader.fontdir_after_private = true;
                }
                parser.pos += 13;
            } else if c.is_ascii_digit() {
                start_binary = cur;
                parser.skip_token();
                have_integer = true;
            } else if have_integer
                && cur + 6 < parser.limit
                && ((c == b'R' && d[cur + 1] == b'D') || (c == b'-' && d[cur + 1] == b'|'))
            {
                // Binary data outside of Subrs and CharStrings: skip it.
                parser.pos = start_binary;
                read_binary_data(&mut parser)?;
                have_integer = false;
            } else if c == b'/' && cur + 2 < parser.limit {
                parser.pos = cur + 1;
                let name_start = parser.pos;
                parser.skip_token();
                if parser.error {
                    return None;
                }
                let name_end = parser.pos.max(name_start);
                let name = &d[name_start..name_end.min(d.len())];
                if !name.is_empty() && name.len() < 22 && parser.pos < parser.limit {
                    self.load_keyword(loader, &mut parser, name);
                }
                have_integer = false;
            } else {
                parser.skip_token();
                have_integer = false;
            }
            if parser.error {
                return None;
            }
            parser.skip_spaces();
        }
        Some(())
    }

    /// `t1_load_keyword` and the callbacks of the keyword table.
    fn load_keyword(&mut self, loader: &mut Loader, parser: &mut Parser, name: &[u8]) {
        const FONTDICT: u8 = 1;
        const PRIVATE: u8 = 2;
        // In which dictionary an entry counts.
        let dict = match name {
            b"FullName" | b"FamilyName" | b"Weight" | b"ItalicAngle" | b"isFixedPitch" | b"UnderlinePosition"
            | b"UnderlineThickness" | b"FSType" | b"FontName" | b"FontBBox" | b"FontMatrix" | b"Encoding"
            | b"BlendDesignPositions" | b"BlendDesignMap" | b"BlendAxisTypes" | b"WeightVector" | b"version" | b"Notice"
            | b"PaintType" | b"FontType" | b"StrokeWidth" => FONTDICT,
            b"lenIV" | b"Subrs" | b"CharStrings" | b"BuildCharArray" | b"lenBuildCharArray" | b"BlueValues"
            | b"OtherBlues" | b"FamilyBlues" | b"FamilyOtherBlues" | b"BlueScale" | b"BlueShift" | b"BlueFuzz"
            | b"StdHW" | b"StdVW" | b"StemSnapH" | b"StemSnapV" | b"ForceBold" | b"UniqueID" | b"LanguageGroup"
            | b"password" | b"RndStemUp" | b"ExpansionFactor" | b"MinFeature" => PRIVATE,
            b"Private" => FONTDICT | PRIVATE,
            _ => return,
        };
        // Every entry is read where it stands, later ones overriding
        // earlier ones; but an entry counts only in its own dictionary, and
        // everything after the first `/Private' is taken to be in it.
        let current = if loader.private_seen { PRIVATE } else { FONTDICT };
        if dict & current == 0 {
            return;
        }
        // Of a synthetic font only the CharStrings of the base font matter.
        if loader.fontdir_after_private && name != b"CharStrings" {
            return;
        }

        let d = parser.d;
        match name {
            b"Private" => loader.private_seen = true,

            b"FullName" | b"FamilyName" | b"Weight" | b"version" | b"Notice" => {
                if let Some(s) = parse_string(parser) {
                    match name {
                        b"FullName" => self.full_name = Some(s),
                        b"FamilyName" => self.family_name = Some(s),
                        b"Weight" => self.weight = Some(s),
                        _ => {}
                    }
                }
            }
            b"FontName" => {
                if let Some(s) = parse_string(parser) {
                    self.font_name = Some(s);
                }
            }
            b"ItalicAngle" | b"UnderlinePosition" | b"UnderlineThickness" | b"FSType" | b"lenIV"
            | b"lenBuildCharArray" | b"UniqueID" | b"LanguageGroup" | b"password" | b"PaintType" | b"FontType"
            | b"StrokeWidth" | b"ExpansionFactor" => {
                if let Some(t) = parse_scalar(parser) {
                    let v = parser.sub(t.start, t.limit).to_int_raw();
                    match name {
                        b"ItalicAngle" => self.italic_angle = v,
                        b"UnderlinePosition" => self.underline_position = v as i16,
                        b"UnderlineThickness" => self.underline_thickness = v as u16,
                        b"FSType" => self.fs_type = Some(v as u16),
                        b"lenIV" => self.len_iv = v,
                        b"lenBuildCharArray" => self.len_buildchar = usize::try_from(v).unwrap_or(0).min(4096),
                        _ => {}
                    }
                }
            }
            b"isFixedPitch" | b"RndStemUp" => {
                if let Some(t) = parse_scalar(parser)
                    && name == b"isFixedPitch"
                {
                    self.is_fixed_pitch = token_bytes(d, &t).starts_with(b"true");
                }
            }
            b"FontBBox" => self.parse_font_bbox(loader, parser),
            b"FontMatrix" => self.parse_font_matrix(parser),
            b"Encoding" => self.parse_encoding(loader, parser),
            b"Subrs" => self.parse_subrs(loader, parser),
            b"CharStrings" => self.parse_charstrings(loader, parser),
            b"BuildCharArray" => {
                parser.skip_spaces();
                if let Some(values) = parser.to_fixed_array(4096, 0) {
                    self.len_buildchar = values.len();
                }
            }
            b"BlendAxisTypes" => parse_blend_axis_types(loader, parser),
            b"BlendDesignPositions" => parse_blend_design_positions(loader, parser),
            b"BlendDesignMap" => parse_blend_design_map(loader, parser),
            b"WeightVector" => parse_weight_vector(loader, parser),
            _ => parse_blend_private(loader, parser, name),
        }
    }

    /// `/FontBBox`: four numbers, or in the `/Blend` dictionary of a
    /// multiple master font four arrays with a number for each design.
    fn parse_font_bbox(&mut self, loader: &mut Loader, parser: &mut Parser) {
        let Some(token) = parser.to_token() else {
            parser.error = true;
            return;
        };
        parser.error = false;
        // An array of arrays?
        let mut inner = parser.sub(token.start + 1, token.limit.saturating_sub(1));
        let nested = inner.to_token().is_some_and(|t| t.kind == TokenType::Array);
        if !nested {
            let mut p = parser.sub(token.start, token.limit);
            if let Some(v) = p.to_fixed_array(4, 0)
                && v.len() == 4
            {
                self.font_bbox = [round_fix(v[0]), round_fix(v[1]), round_fix(v[2]), round_fix(v[3])];
            } else {
                parser.error = true;
            }
            return;
        }
        let n = loader.blend.num_designs;
        if !loader.blend_allocated || n == 0 {
            return;
        }
        let mut p = parser.sub(token.start + 1, token.limit.saturating_sub(1));
        let mut columns: Vec<Vec<i64>> = Vec::new();
        for _ in 0..4 {
            p.skip_spaces();
            match p.to_fixed_array(n, 0) {
                Some(v) if v.len() == n => columns.push(v),
                _ => {
                    parser.error = true;
                    return;
                }
            }
        }
        let bboxes: Vec<[i64; 4]> = (0..n)
            .map(|i| {
                [round_fix(columns[0][i]), round_fix(columns[1][i]), round_fix(columns[2][i]), round_fix(columns[3][i])]
            })
            .collect();
        // FreeType stores the box of the first design where the font's own
        // box is kept, and that is the box PDFium is given.
        self.font_bbox = bboxes[0];
        loader.blend.bboxes = bboxes;
    }

    /// `t1_parse_font_matrix`.
    fn parse_font_matrix(&mut self, parser: &mut Parser) {
        parser.skip_spaces();
        let mut temp = parser.to_fixed_array(6, 3).unwrap_or_default();
        let temp_scale = temp.get(3).map_or(0, |v| v.abs());
        if temp.len() < 6 || temp_scale == 0 {
            parser.error = true;
            return;
        }
        // The atypical case: the units per em come from the matrix.
        if temp_scale != 0x10000 {
            self.units_per_em = div_fix(1000, temp_scale) as u16;
            temp[0] = div_fix(temp[0], temp_scale);
            temp[1] = div_fix(temp[1], temp_scale);
            temp[2] = div_fix(temp[2], temp_scale);
            temp[4] = div_fix(temp[4], temp_scale);
            temp[5] = div_fix(temp[5], temp_scale);
            temp[3] = if temp[3] < 0 { -0x10000 } else { 0x10000 };
        }
        self.font_matrix = FixedMatrix { xx: temp[0], yx: temp[1], xy: temp[2], yy: temp[3] };
        // The offsets must be expressed in integer font units.
        self.font_offset = Vector::new(temp[4] >> 16, temp[5] >> 16);
    }

    /// `parse_encoding`.
    fn parse_encoding(&mut self, loader: &mut Loader, parser: &mut Parser) {
        let d = parser.d;
        parser.skip_spaces();
        let Some(c) = parser.peek() else {
            parser.error = true;
            return;
        };

        // A number or `[': the encoding is an array.
        if c.is_ascii_digit() || c == b'[' {
            let only_immediates = c == b'[';
            let count = if only_immediates {
                parser.pos += 1;
                256
            } else {
                parser.to_int()
            };
            let array_size = count.clamp(0, 256) as usize;
            parser.skip_spaces();
            if parser.pos >= parser.limit {
                return;
            }

            // PostScript happily allows overwriting of encoding arrays.
            loader.encoding_names = vec![None; array_size];

            // Records of the form `charcode /charname': a number followed by
            // an immediate name. This also skips what cleans the array
            // first, `0 1 255 { 1 index exch /.notdef put } for'. An array
            // given as `[ ... ]' has names only.
            let mut n = 0i64;
            parser.skip_spaces();
            while parser.pos < parser.limit {
                let cur = parser.pos;
                let c = d[cur];
                // Stop at `def' or `]'.
                if c == b'd'
                    && cur + 3 < parser.limit
                    && d[cur + 1] == b'e'
                    && d[cur + 2] == b'f'
                    && is_ps_delim(d[cur + 3])
                {
                    parser.pos = cur + 3;
                    break;
                }
                if c == b']' {
                    parser.pos = cur + 1;
                    break;
                }

                if c.is_ascii_digit() || only_immediates {
                    let charcode = if only_immediates {
                        n
                    } else {
                        let v = parser.to_int();
                        parser.skip_spaces();
                        if parser.pos == cur {
                            parser.error = true;
                            return;
                        }
                        v
                    };
                    let cur = parser.pos;
                    if cur + 2 < parser.limit && d[cur] == b'/' && n < count {
                        parser.pos = cur + 1;
                        parser.skip_token();
                        if parser.pos >= parser.limit || parser.error {
                            return;
                        }
                        let name = &d[cur + 1..parser.pos];
                        if n < array_size as i64 {
                            // A code outside of the array is an error.
                            let slot = usize::try_from(charcode).ok().and_then(|i| loader.encoding_names.get_mut(i));
                            let Some(slot) = slot else {
                                parser.error = true;
                                return;
                            };
                            *slot = Some(name.to_vec());
                        }
                        n += 1;
                    } else if only_immediates {
                        // Not a Type 1 encoding; stop rather than loop.
                        parser.error = true;
                        return;
                    }
                } else {
                    parser.skip_token();
                    if parser.error {
                        return;
                    }
                }
                parser.skip_spaces();
            }
            self.encoding_type = EncodingType::Array;
        } else {
            // One of the encodings that have a name.
            let rest = &d[parser.pos..parser.limit];
            if rest.len() > 17 && rest.starts_with(b"StandardEncoding") {
                self.encoding_type = EncodingType::Standard;
            } else if rest.len() > 15 && rest.starts_with(b"ExpertEncoding") {
                self.encoding_type = EncodingType::Expert;
            } else if rest.len() > 18 && rest.starts_with(b"ISOLatin1Encoding") {
                self.encoding_type = EncodingType::IsoLatin1;
            }
        }
    }

    /// Copies a subroutine or charstring into the pool, decrypted.
    fn add_code(&mut self, code: &[u8], min_len_over_iv: usize) -> Option<(u32, u32)> {
        let start = self.pool.len();
        if self.len_iv >= 0 {
            let len_iv = usize::try_from(self.len_iv).ok()?;
            if code.len() < len_iv + min_len_over_iv {
                return None;
            }
            self.pool.extend_from_slice(code);
            t1_decrypt(&mut self.pool[start..], 4330);
            // The first lenIV bytes are random.
            self.pool.drain(start..start + len_iv);
        } else {
            // A lenIV of -1 says that the charstrings are not encrypted.
            self.pool.extend_from_slice(code);
        }
        Some((u32::try_from(start).ok()?, u32::try_from(self.pool.len() - start).ok()?))
    }

    /// `parse_subrs`.
    fn parse_subrs(&mut self, loader: &mut Loader, parser: &mut Parser) {
        let d = parser.d;
        parser.skip_spaces();
        // An empty array.
        if parser.peek() == Some(b'[') {
            parser.skip_token();
            parser.skip_spaces();
            if parser.peek() != Some(b']') {
                parser.error = true;
            }
            return;
        }
        let num_subrs = parser.to_int();
        if num_subrs < 0 {
            parser.error = true;
            return;
        }
        let pos_before_array = parser.pos;
        // Position the parser right before the `dup' of the first subr.
        parser.skip_token(); // `array'
        if parser.error {
            return;
        }
        parser.skip_spaces();
        // A subroutine certainly needs more than 8 bytes. An array that
        // cannot be full is one of a subsetted font which has kept the
        // numbers of the subroutines it has left: then only those count.
        // In any other font a number the font leaves out is an empty
        // subroutine.
        let room = (parser.limit - pos_before_array) >> 3;
        let declared = usize::try_from(num_subrs).unwrap_or(usize::MAX);
        let is_sparse = declared > room;
        let max_subrs = declared.min(room);
        let mut count = 0usize;
        if !loader.subrs_done && !is_sparse {
            self.subrs = vec![Some((0, 0)); max_subrs];
        }

        // The format is simple: `dup index size RD data NP'.
        loop {
            // Out of data, or the next token is not `dup': done.
            if parser.pos + 4 >= parser.limit || !d[parser.pos..].starts_with(b"dup") {
                break;
            }
            parser.skip_token(); // `dup'
            let idx = parser.to_int();
            let Some((base, size)) = read_binary_data(parser) else {
                return;
            };
            // The binary string is followed by one token, e.g. `NP' (bound
            // to `noaccess put'), or by the two tokens `noaccess' and `put'.
            parser.skip_token();
            if parser.error {
                return;
            }
            parser.skip_spaces();
            if parser.pos + 4 < parser.limit && d[parser.pos..].starts_with(b"put") {
                parser.skip_token();
                parser.skip_spaces();
            }

            // With synthetic fonts it is possible to get here twice.
            if loader.subrs_done {
                continue;
            }
            let slot = usize::try_from(idx).ok().filter(|&i| i < if is_sparse { MAX_SUBRS } else { max_subrs });
            let Some(idx) = slot.filter(|_| count < max_subrs) else {
                parser.error = true;
                return;
            };
            count += usize::from(is_sparse);
            // Some fonts define empty subr records; they are kept as such.
            let Some(range) = self.add_code(&d[base..base + size], 0) else {
                parser.error = true;
                return;
            };
            if idx >= self.subrs.len() {
                self.subrs.resize(idx + 1, None);
            }
            self.subrs[idx] = Some(range);
        }
        loader.subrs_done = true;
    }

    /// `parse_charstrings`.
    fn parse_charstrings(&mut self, loader: &mut Loader, parser: &mut Parser) {
        let d = parser.d;
        let num_glyphs = parser.to_int();
        // Some fonts like Optima-Oblique not only define the /CharStrings
        // array but access it also.
        if num_glyphs <= 0 {
            parser.error = num_glyphs < 0;
            return;
        }
        // A glyph certainly needs more than 8 bytes. There is room for a few
        // glyphs more than the font announces.
        let max_glyphs = usize::try_from(num_glyphs).unwrap_or(0).min((parser.limit - parser.pos) >> 3) + 1 + 5;
        let max_glyphs = max_glyphs.min(MAX_GLYPHS);

        let mut names: Vec<Vec<u8>> = Vec::new();
        let mut codes: Vec<(u32, u32)> = Vec::new();
        let mut notdef_index = None;
        let mut n = 0usize;

        loop {
            // The format is simple: `/glyphname size RD data ND'.
            parser.skip_spaces();
            let cur = parser.pos;
            if cur >= parser.limit {
                break;
            }
            // Stop at `def' or `end'.
            if cur + 3 < parser.limit && is_ps_delim(d[cur + 3]) {
                // There are fonts which have
                //   /CharStrings 118 dict def
                //   Private begin
                //   CharStrings begin
                // so `def' is ignored if no charstring has been seen.
                if d[cur..].starts_with(b"def") && n > 0 {
                    break;
                }
                if d[cur..].starts_with(b"end") {
                    break;
                }
            }

            parser.skip_token();
            if parser.pos >= parser.limit {
                parser.error = true;
            }
            if parser.error {
                return;
            }

            if d[cur] == b'/' {
                if cur + 2 >= parser.limit {
                    parser.error = true;
                    return;
                }
                let name = &d[cur + 1..parser.pos];
                let Some((base, size)) = read_binary_data(parser) else {
                    return;
                };
                // For some non-standard fonts like `Optima', which provide
                // different outlines depending on the resolution, it is
                // possible to get here twice.
                if loader.charstrings_done {
                    continue;
                }
                let range = if n < max_glyphs { self.add_code(&d[base..base + size], 1) } else { None };
                let Some(range) = range else {
                    parser.error = true;
                    return;
                };
                if name == b".notdef" {
                    notdef_index = Some(n);
                }
                names.push(name.to_vec());
                codes.push(range);
                n += 1;
            }
        }

        if loader.charstrings_done {
            return;
        }
        if n == 0 {
            parser.error = true;
            return;
        }
        loader.charstrings_done = true;

        match notdef_index {
            // /.notdef is found but does not occupy index 0: swap them.
            Some(i) if i != 0 => {
                names.swap(0, i);
                codes.swap(0, i);
            }
            Some(_) => {}
            // /.notdef is undefined: the glyph at index 0 goes to the end
            // and a .notdef of our own takes its place.
            None => {
                // 0 333 hsbw endchar
                let notdef_glyph = [0x8B, 0xF7, 0xE1, 0x0D, 0x0E];
                let start = self.pool.len();
                self.pool.extend_from_slice(&notdef_glyph);
                let first_name = std::mem::replace(&mut names[0], b".notdef".to_vec());
                let first_code = std::mem::replace(&mut codes[0], (start as u32, notdef_glyph.len() as u32));
                names.push(first_name);
                codes.push(first_code);
            }
        }
        self.glyph_names = names;
        self.charstrings = codes;
    }

    pub(crate) fn num_glyphs(&self) -> u32 {
        self.charstrings.len() as u32
    }

    fn charstring(&self, glyph: u32) -> Option<&[u8]> {
        let &(start, len) = self.charstrings.get(glyph as usize)?;
        self.pool.get(start as usize..start as usize + len as usize)
    }

    /// `T1_Load_Glyph` for an unscaled, unhinted load: the outline in font
    /// units and the advance, an integer. `weights` is the weight vector in
    /// force for a multiple master font.
    pub(crate) fn load_glyph(&self, glyph: u32, weights: &[i32]) -> Option<GlyphProgramResult> {
        let charstring = self.charstring(glyph)?;
        let source = Source { font: self, weights };
        let mut result = run_charstring(&source, charstring)?;
        let mut advance = fixed_to_int(i64::from(result.advance_x));

        // Apply the font matrix, if any.
        if !self.font_matrix.is_identity() {
            result.outline.transform(&self.font_matrix);
            advance = mul_fix(advance, self.font_matrix.xx);
        }
        if self.font_offset.x != 0 || self.font_offset.y != 0 {
            result.outline.translate(self.font_offset.x, self.font_offset.y);
            advance += self.font_offset.x;
        }
        result.advance_x = advance.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        Some(result)
    }
}

struct Source<'a> {
    font: &'a Type1Font,
    weights: &'a [i32],
}

impl CharstringSource for Source<'_> {
    fn is_type1(&self) -> bool {
        true
    }
    fn local_subr(&self, number: i32) -> Option<&[u8]> {
        let (start, len) = (*self.font.subrs.get(usize::try_from(number).ok()?)?)?;
        self.font.pool.get(start as usize..start as usize + len as usize)
    }
    fn global_subr(&self, _number: i32) -> Option<&[u8]> {
        None
    }
    /// `t1_lookup_glyph_by_stdcharcode_ps`.
    fn seac_component(&self, code: i32) -> Option<&[u8]> {
        let name = standard_encoding_name(u8::try_from(code).ok()?).as_bytes();
        let glyph = self.font.glyph_names.iter().position(|g| g == name)?;
        self.font.charstring(glyph as u32)
    }
    fn weight_vector(&self) -> &[i32] {
        self.weights
    }
    fn len_buildchar(&self) -> usize {
        self.font.len_buildchar
    }
}

/// `read_pfb_tag`: the tag of a PFB segment, its size, and where its data
/// starts.
fn read_pfb_tag(d: &[u8], pos: usize) -> Option<(u16, usize, usize)> {
    let b = d.get(pos..pos + 2)?;
    let tag = u16::from_be_bytes([b[0], b[1]]);
    if tag == 0x8001 || tag == 0x8002 {
        let s = d.get(pos + 2..pos + 6)?;
        let size = u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize;
        return Some((tag, size, pos + 6));
    }
    Some((tag, 0, pos + 2))
}

/// `read_binary_data`: `size RD data` (or `size -| data`); gives where the
/// data starts and its size, and leaves the cursor after it.
fn read_binary_data(parser: &mut Parser) -> Option<(usize, usize)> {
    let range = binary_data_range(parser);
    parser.error |= range.is_none();
    range
}

fn binary_data_range(parser: &mut Parser) -> Option<(usize, usize)> {
    parser.skip_spaces();
    if !parser.peek().is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    let s = parser.to_int();
    parser.skip_token(); // `RD' or `-|' or something else
    // There is only one whitespace character after the `RD' or `-|' token.
    let base = parser.pos + 1;
    if s >= 0 && base <= parser.limit && (s as usize) < parser.limit - base && !parser.error {
        parser.pos = base + s as usize;
        return Some((base, s as usize));
    }
    None
}

/// `T1_Get_Private_Dict`: the encrypted part of the font, decrypted.
fn get_private_dict(data: &[u8], in_pfb: bool, base: &[u8]) -> Option<Vec<u8>> {
    let mut private: Vec<u8>;
    if in_pfb {
        // The private dictionary can be made of several segments.
        private = Vec::new();
        let mut pos = 6 + base.len();
        while let Some((0x8002, size, start)) = read_pfb_tag(data, pos) {
            // A segment that is cut short does not count.
            let end = start.saturating_add(size);
            let Some(segment) = data.get(start..end) else {
                break;
            };
            private.extend_from_slice(segment);
            pos = end;
        }
        if private.is_empty() {
            return None;
        }
    } else {
        // Look for the `eexec' keyword; it must be real, not in a comment
        // or in a string.
        let limit = base.len();
        let mut cur = 0usize;
        let found;
        'again: loop {
            loop {
                if base[cur] == b'e' && cur + 9 < limit && &base[cur + 1..cur + 5] == b"exec" {
                    break;
                }
                cur += 1;
                if cur >= limit {
                    return None;
                }
            }
            // Walk the tokens up to it.
            let mut parser = Parser::new(base);
            parser.limit = cur + 10;
            while parser.pos < parser.limit {
                if base[parser.pos] == b'e'
                    && parser.pos + 5 < parser.limit
                    && &base[parser.pos + 1..parser.pos + 5] == b"exec"
                {
                    found = parser.pos;
                    break 'again;
                }
                parser.skip_token();
                if parser.error {
                    break;
                }
                parser.skip_spaces();
            }
            // Not the right `eexec'; go on searching after it.
            cur = parser.limit;
            if cur >= limit {
                return None;
            }
        }

        let mut cur = found + 5;
        // The first cipher byte must not be whitespace, but fonts with two
        // line feeds have been seen: skip all whitespace, a carriage return
        // only where it is not what ends the lines.
        let rest = &base[cur..];
        let pos_lf = rest.iter().position(|&b| b == b'\n');
        let pos_cr = rest.iter().position(|&b| b == b'\r');
        let test_cr = match (pos_lf, pos_cr) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(lf), Some(cr)) => lf > cr,
        };
        while cur < limit && (matches!(base[cur], b' ' | b'\t' | b'\n') || (test_cr && base[cur] == b'\r')) {
            cur += 1;
        }
        if cur >= limit {
            return None;
        }

        // Binary or hexadecimal? Four hexadecimal digits say the latter.
        let rest = &base[cur..];
        if rest.len() > 3 && rest[..4].iter().all(u8::is_ascii_hexdigit) {
            private = Vec::with_capacity(rest.len() / 2);
            let mut high: Option<u8> = None;
            for &c in rest {
                if is_ps_space(c) {
                    continue;
                }
                let Some(v) = (c as char).to_digit(16) else {
                    break;
                };
                match high.take() {
                    None => high = Some(v as u8),
                    Some(h) => private.push((h << 4) | v as u8),
                }
            }
        } else {
            private = rest.to_vec();
        }
    }

    t1_decrypt(&mut private, 55665);
    if private.len() < 4 {
        return None;
    }
    // The four random bytes at the beginning become whitespace.
    private[..4].fill(b' ');
    Some(private)
}

/// `t1_allocate_blend`: fixes the number of designs and axes; `false` where
/// the font contradicts itself.
fn allocate_blend(loader: &mut Loader, num_designs: usize, num_axis: usize) -> bool {
    loader.blend_allocated = true;
    let blend = &mut loader.blend;
    if num_designs > 0 {
        if blend.num_designs == 0 {
            blend.num_designs = num_designs;
        } else if blend.num_designs != num_designs {
            return false;
        }
    }
    if num_axis > 0 {
        if blend.num_axis != 0 && blend.num_axis != num_axis {
            return false;
        }
        blend.num_axis = num_axis;
    }
    true
}

/// `parse_blend_axis_types`: `/BlendAxisTypes [/Weight /Width]`.
fn parse_blend_axis_types(loader: &mut Loader, parser: &mut Parser) {
    let d = parser.d;
    let Some((tokens, count)) = parser.to_token_array(MAX_MM_AXIS) else {
        parser.error = false;
        return;
    };
    if count == 0 || count > MAX_MM_AXIS || !allocate_blend(loader, 0, count) {
        parser.error = true;
        return;
    }
    let mut names = Vec::new();
    for t in &tokens {
        let mut name = token_bytes(d, t);
        if name.first() == Some(&b'/') {
            name = &name[1..];
        }
        if name.is_empty() {
            parser.error = true;
            return;
        }
        names.push(name.to_vec());
    }
    loader.blend.axis_names = names;
}

/// `parse_blend_design_positions`:
/// `/BlendDesignPositions [[0 0][1 0][0 1][1 1]]`.
fn parse_blend_design_positions(loader: &mut Loader, parser: &mut Parser) {
    let Some((design_tokens, num_designs)) = parser.to_token_array(MAX_MM_DESIGNS) else {
        parser.error = false;
        return;
    };
    if num_designs == 0 || num_designs > MAX_MM_DESIGNS {
        parser.error = true;
        return;
    }
    let mut design_pos: Vec<Vec<i64>> = Vec::new();
    let mut num_axis = 0;
    for (n, token) in design_tokens.iter().enumerate() {
        let mut p = parser.sub(token.start, token.limit);
        let Some((axis_tokens, n_axis)) = p.to_token_array(MAX_MM_AXIS) else {
            parser.error = true;
            return;
        };
        if n == 0 {
            if n_axis == 0 || n_axis > MAX_MM_AXIS {
                parser.error = true;
                return;
            }
            num_axis = n_axis;
            if !allocate_blend(loader, num_designs, num_axis) {
                parser.error = true;
                return;
            }
        } else if n_axis != num_axis {
            parser.error = true;
            return;
        }
        design_pos.push(axis_tokens.iter().map(|t| parser.sub(t.start, t.limit).to_fixed(0)).collect());
    }
    loader.blend.design_pos = design_pos;
}

/// `parse_blend_design_map`:
/// `/BlendDesignMap [[[50 0][1450 1]][[50 0][1450 1]]]`.
fn parse_blend_design_map(loader: &mut Loader, parser: &mut Parser) {
    let Some((axis_tokens, num_axis)) = parser.to_token_array(MAX_MM_AXIS) else {
        parser.error = false;
        return;
    };
    if num_axis == 0 || num_axis > MAX_MM_AXIS || !allocate_blend(loader, 0, num_axis) {
        parser.error = true;
        return;
    }
    let mut maps = Vec::new();
    for token in &axis_tokens {
        let mut p = parser.sub(token.start, token.limit);
        let Some((point_tokens, num_points)) = p.to_token_array(MAX_MM_MAP_POINTS) else {
            parser.error = true;
            return;
        };
        if num_points == 0 || num_points > MAX_MM_MAP_POINTS {
            parser.error = true;
            return;
        }
        let mut map = DesignMap::default();
        for pt in &point_tokens {
            // Without the delimiting brackets.
            let mut q = parser.sub(pt.start + 1, pt.limit.saturating_sub(1));
            map.design_points.push(q.to_int());
            map.blend_points.push(q.to_fixed(0));
        }
        maps.push(map);
    }
    loader.blend.design_map = maps;
}

/// `parse_weight_vector`: `/WeightVector [0.3158 0.1349 0.3849 0.1644]`.
fn parse_weight_vector(loader: &mut Loader, parser: &mut Parser) {
    let Some((tokens, num_designs)) = parser.to_token_array(MAX_MM_DESIGNS) else {
        parser.error = false;
        return;
    };
    if num_designs == 0 || num_designs > MAX_MM_DESIGNS {
        parser.error = true;
        return;
    }
    if !loader.blend_allocated || loader.blend.num_designs == 0 {
        if !allocate_blend(loader, num_designs, 0) {
            parser.error = true;
            return;
        }
    } else if loader.blend.num_designs != num_designs {
        parser.error = true;
        return;
    }
    loader.blend.default_weight_vector =
        tokens.iter().map(|t| parser.sub(t.start, t.limit).to_fixed(0) as i32).collect();
    loader.blend.has_weight_vector = true;
}

/// An entry of `/Private` in the `/Blend` dictionary: every value is an
/// array with a number for each design, as in
/// `/StdHW [[17 140 17 160]]` or `/BlueScale [0.03963 0.03963 0.03963 0.03963]`.
/// Entries of the ordinary Private dictionary are not wanted here.
fn parse_blend_private(loader: &mut Loader, parser: &mut Parser, name: &[u8]) {
    let n = if loader.blend_allocated { loader.blend.num_designs } else { 0 };
    let d = parser.d;
    let scalar = matches!(name, b"BlueScale" | b"BlueShift" | b"BlueFuzz" | b"ForceBold");
    if scalar {
        // `ps_parser_load_field`: an array is an error in a font without a
        // blend.
        let start = parser.pos;
        let token = parser.to_token();
        parser.error = match &token {
            None => true,
            Some(t) => t.kind == TokenType::Array && n == 0,
        };
        if parser.error || token.is_none_or(|t| t.kind != TokenType::Array) {
            return;
        }
        parser.pos = start;
    }
    // `ps_parser_load_field_table`: what is not an array is ignored.
    let array = parser.to_token_array(64);
    parser.error = false;
    let Some((tokens, count)) = array else {
        return;
    };
    if n == 0 {
        return;
    }
    let look = *parser;
    let number = |t: &Token| -> i64 {
        let s = token_bytes(d, t);
        if s.starts_with(b"true") {
            0x10000
        } else if s.starts_with(b"false") {
            0
        } else {
            look.sub(t.start, t.limit).to_fixed(0)
        }
    };
    let mut values: Vec<Vec<i64>> = Vec::new();
    if scalar {
        // One value: `[a b c d]`.
        if count != n || tokens.iter().any(|t| t.kind == TokenType::Array) {
            return;
        }
        values.push(tokens.iter().map(number).collect());
    } else {
        // Several values: `[[a b c d][e f g h]]`.
        if tokens.is_empty() || tokens.iter().any(|t| t.kind != TokenType::Array) {
            return;
        }
        for t in &tokens {
            let mut p = look.sub(t.start, t.limit);
            let Some((inner, inner_count)) = p.to_token_array(MAX_MM_DESIGNS) else {
                return;
            };
            if inner_count != n {
                return;
            }
            values.push(inner.iter().map(number).collect());
        }
    }
    let privates = &mut loader.blend.privates;
    if let Some(entry) = privates.iter_mut().find(|(k, _)| k == name) {
        entry.1 = values;
    } else {
        privates.push((name.to_vec(), values));
    }
}

impl Blend {
    /// `T1_Set_MM_Design` and `t1_set_mm_blend`: the weight vector of the
    /// design at these coordinates (one for each axis, in the units of the
    /// design map: 50 to 1450 for the weight of PDFium's fonts).
    /// Coordinates beyond the ends of an axis count as its ends.
    pub(crate) fn design_to_weight_vector(&self, coords: &[i64]) -> Vec<i32> {
        // The blend coordinates through the design map.
        let mut final_blends = [0i64; MAX_MM_AXIS];
        for (n, map) in self.design_map.iter().enumerate().take(MAX_MM_AXIS) {
            let designs = &map.design_points;
            let blends = &map.blend_points;
            let num_points = designs.len().min(blends.len());
            if num_points == 0 {
                continue;
            }
            // A default value where there is no coordinate.
            let design = match coords.get(n) {
                Some(&c) => c,
                None => (designs[num_points - 1] - designs[0]) / 2,
            };
            let mut before = None;
            let mut after = None;
            let mut the_blend = None;
            for p in 0..num_points {
                let p_design = designs[p];
                // An exact match?
                if design == p_design {
                    the_blend = Some(blends[p]);
                    break;
                }
                if design < p_design {
                    after = Some(p);
                    break;
                }
                before = Some(p);
            }
            // Interpolate if necessary.
            final_blends[n] = match (the_blend, before, after) {
                (Some(b), _, _) => b,
                (None, None, _) => blends[0],
                (None, Some(_), None) => blends[num_points - 1],
                // As FreeType has it: the blend at `before' is not added.
                (None, Some(b), Some(a)) => {
                    mul_div(design - designs[b], blends[a] - blends[b], designs[a] - designs[b])
                }
            };
        }

        // The weight vector from the blend coordinates.
        let mut weights = Vec::with_capacity(self.num_designs);
        for n in 0..self.num_designs {
            let mut result: i64 = 0x10000;
            for (m, &blend) in final_blends.iter().enumerate().take(self.num_axis) {
                // The position on this axis.
                let mut factor = blend;
                if n & (1 << m) == 0 {
                    factor = 0x10000 - factor;
                }
                if factor <= 0 {
                    result = 0;
                    break;
                } else if factor >= 0x10000 {
                    continue;
                }
                result = mul_fix(result, factor);
            }
            weights.push(result as i32);
        }
        weights
    }

    /// `T1_Get_Multi_Master`: the least and the greatest design coordinate
    /// of an axis.
    pub(crate) fn axis_range(&self, axis: usize) -> Option<(i64, i64)> {
        let map = self.design_map.get(axis)?;
        Some((*map.design_points.first()?, *map.design_points.last()?))
    }

    /// `T1_Get_MM_Var`: the design coordinate of an axis that the weight
    /// vector of the font file stands for, as 16.16.
    pub(crate) fn axis_default(&self, axis: usize) -> Option<i64> {
        // `mm_weights_unmap`
        let w = |i: usize| self.default_weight_vector.get(i).map_or(0, |&v| i64::from(v));
        let ncv = match (self.num_axis, axis) {
            (1, 0) => w(1),
            (2, 0) => w(3) + w(1),
            (2, 1) => w(3) + w(2),
            (3, 0) => w(7) + w(5) + w(3) + w(1),
            (3, 1) => w(7) + w(6) + w(3) + w(2),
            (3, 2) => w(7) + w(6) + w(5) + w(4),
            (4, 0) => w(15) + w(13) + w(11) + w(9) + w(7) + w(5) + w(3) + w(1),
            (4, 1) => w(15) + w(14) + w(11) + w(10) + w(7) + w(6) + w(3) + w(2),
            (4, 2) => w(15) + w(14) + w(13) + w(12) + w(7) + w(6) + w(5) + w(4),
            (4, 3) => w(15) + w(14) + w(13) + w(12) + w(11) + w(10) + w(9) + w(8),
            _ => return None,
        };
        // `mm_axis_unmap`
        let map = self.design_map.get(axis)?;
        let designs = &map.design_points;
        let blends = &map.blend_points;
        let num_points = designs.len().min(blends.len());
        if num_points == 0 {
            return None;
        }
        if ncv <= blends[0] {
            return Some(designs[0] << 16);
        }
        for j in 1..num_points {
            if ncv <= blends[j] {
                return Some(
                    (designs[j - 1] + mul_div(ncv - blends[j - 1], designs[j] - designs[j - 1], blends[j] - blends[j - 1]))
                        << 16,
                );
            }
        }
        Some(designs[num_points - 1] << 16)
    }

    /// The font bounding box of the design a weight vector stands for:
    /// xMin, yMin, xMax, yMax, 16.16. FreeType does not compute it.
    pub(crate) fn blended_bbox(&self, weights: &[i32]) -> Option<[i64; 4]> {
        if self.bboxes.len() != self.num_designs || weights.len() != self.num_designs {
            return None;
        }
        let mut out = [0i64; 4];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = self.bboxes.iter().zip(weights).map(|(b, &w)| mul_fix(b[i], i64::from(w))).sum();
        }
        Some(out)
    }

    /// The values of an entry of the Private dictionary in the design a
    /// weight vector stands for, 16.16. FreeType does not compute them.
    pub(crate) fn blended_private(&self, key: &[u8], weights: &[i32]) -> Option<Vec<i64>> {
        if weights.len() != self.num_designs {
            return None;
        }
        let (_, values) = self.privates.iter().find(|(k, _)| k == key)?;
        Some(values.iter().map(|v| v.iter().zip(weights).map(|(&a, &w)| mul_fix(a, i64::from(w))).sum()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        let mut p = Parser::new(b"  -12.5 16#FF 0.3158 1e3 .5 -.25 +7 abc 99999 0.001");
        assert_eq!(p.to_int(), -12);
        p.skip_token();
        assert_eq!(p.to_int(), 255);
        assert_eq!(p.to_fixed(0), 20696); // 0.3158
        assert_eq!(p.to_fixed(0), 1000 << 16);
        assert_eq!(p.to_fixed(0), 0x8000);
        assert_eq!(p.to_fixed(0), -0x4000);
        assert_eq!(p.to_int(), 7);
        assert_eq!(p.to_int(), 0); // not a number: nothing is consumed
        p.skip_token();
        assert_eq!(p.to_fixed(0), 0x7FFF_FFFF); // too large for 16.16
        assert_eq!(p.to_fixed(3), 0x10000); // 0.001 * 1000
    }

    #[test]
    fn tokens() {
        let mut p = Parser::new(b"/Name (a (nested) \\) string) [1 [2 3] 4] {proc {x} (}) } <48 65> << >> end");
        let kinds: Vec<TokenType> = std::iter::from_fn(|| p.to_token()).map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenType::Key,
                TokenType::String,
                TokenType::Array,
                TokenType::Array,
                TokenType::Any,
                TokenType::Any,
                TokenType::Any,
                TokenType::Any
            ]
        );
        let mut p = Parser::new(b"[[0 0][1 0] [0 1]\n[1 1]]");
        let (tokens, count) = p.to_token_array(16).unwrap();
        assert_eq!((tokens.len(), count), (4, 4));
        // In a procedure the character after a string is passed over.
        assert!(Parser::new(b"{(x)}").to_token().is_none());
        assert!(Parser::new(b"{(x)}}").to_token().is_some());
        // A stray delimiter is an error, and does not move the cursor.
        let mut p = Parser::new(b") x");
        p.skip_token();
        assert!(p.error);
        assert_eq!(p.pos, 0);
    }

    #[test]
    fn decrypt_round_trip() {
        // Encrypt with the inverse cipher, then decrypt.
        let plain = b"    /Private 5 dict".to_vec();
        let mut seed = 55665u16;
        let mut cipher = Vec::new();
        for &p in &plain {
            let c = p ^ (seed >> 8) as u8;
            seed = (u16::from(c).wrapping_add(seed)).wrapping_mul(52845).wrapping_add(22719);
            cipher.push(c);
        }
        t1_decrypt(&mut cipher, 55665);
        assert_eq!(cipher, plain);
    }

    #[test]
    fn design_to_weights() {
        let blend = Blend {
            num_designs: 4,
            num_axis: 2,
            design_map: vec![
                DesignMap { design_points: vec![50, 1450], blend_points: vec![0, 0x10000] },
                DesignMap { design_points: vec![50, 1450], blend_points: vec![0, 0x10000] },
            ],
            default_weight_vector: vec![20696, 8841, 25225, 10774],
            ..Blend::default()
        };
        assert_eq!(blend.design_to_weight_vector(&[50, 50]), vec![0x10000, 0, 0, 0]);
        assert_eq!(blend.design_to_weight_vector(&[1450, 1450]), vec![0, 0, 0, 0x10000]);
        assert_eq!(blend.design_to_weight_vector(&[1450, 50]), vec![0, 0x10000, 0, 0]);
        // Beyond the ends.
        assert_eq!(blend.design_to_weight_vector(&[-5, 9000]), vec![0, 0, 0x10000, 0]);
        // The middle of both axes: a quarter each.
        assert_eq!(blend.design_to_weight_vector(&[750, 750]), vec![0x4000; 4]);
        assert_eq!(blend.axis_range(0), Some((50, 1450)));
        // 0.1644 + 0.1349 of 1400 above 50; 0.1644 + 0.3849 likewise.
        assert_eq!(blend.axis_default(0), Some(469 << 16));
        assert_eq!(blend.axis_default(1), Some(819 << 16));
    }

    #[test]
    fn not_type1() {
        assert!(Type1Font::parse(b"").is_none());
        assert!(Type1Font::parse(b"%!PS-AdobeFont-1.0: X\n/FontName /X def\n").is_none());
        assert!(Type1Font::parse(&[0x80, 0x01, 0xFF, 0xFF, 0xFF, 0x7F, b'%']).is_none());
        assert!(Type1Font::parse(b"hello world, this is not a font at all").is_none());
    }
}
