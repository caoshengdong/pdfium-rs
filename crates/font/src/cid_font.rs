// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_cidfont.cpp, cpdf_cidfont.h

//! CID-keyed fonts, mapping multi-byte characters to glyphs using CMaps.
//! See ISO 32000-1:2008, section 9.7.2.

use std::cell::{Cell, OnceCell};
use std::rc::Rc;
use std::sync::Arc;

use fxcrt::codepage::CodePage;
use fxcrt::unicode::BOX_DRAWINGS_LIGHT_VERICAL;
use fxcrt::{ByteString, FloatRect, Matrix, Point16, Rect};
use fxge::Face;
use fxge::font::FontType;
use fxge::font_gsub_table::CttGsubTable;
use fxge::font_util::{FONT_WEIGHT_NORMAL, unicode_from_adobe_name};
use parser::{Array, Object, StreamAcc};

use crate::cid_font_tables::JAPAN1_VERTICAL_CIDS;
use crate::cid_set::CidSet;
use crate::cid2unicode_map::Cid2UnicodeMap;
use crate::cmap::{CMap, CidCoding};
use crate::cmap_parser::CMapParser;
use crate::font::{
    FontBase, FontImpl, MAC_ROMAN_CHAR_MAP, check_font_metrics, get_adobe_char_name,
    use_tt_charmap, use_tt_charmap_unicode,
};
use crate::font_encoding::{FontEncoding, char_code_from_unicode_for_encoding};
use crate::font_globals::FontGlobals;

/// `CIDTransform`: how to turn and move a glyph for vertical writing.
/// [`CidFont::cid_transform_to_float`] gives the value of each number; the
/// first four are those of a matrix, the last two are in ems.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CidTransform {
    pub cid: u16,
    pub a: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
    pub e: u8,
    pub f: u8,
}

/// `LowHighVal`: a value for a range of CIDs: the width, or the vertical
/// advance.
#[derive(Clone, Copy, Debug)]
struct LowHighVal {
    low: i32,
    high: i32,
    val: i32,
}

/// `LowHighValXY`, with the vertical origin.
#[derive(Clone, Copy, Debug)]
struct LowHighValXy {
    range: LowHighVal,
    x: i32,
    y: i32,
}

impl LowHighVal {
    /// `IsMetricForCID`
    fn is_metric_for_cid(&self, cid: u16) -> bool {
        (self.low..=self.high).contains(&i32::from(cid))
    }
}

/// `CPDF_CIDFont::CIDFontType`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CidFontType {
    /// `CIDFontType0`
    Type1,
    /// `CIDFontType2`
    TrueType,
}

/// `kCharsetCodePages`
fn charset_code_page(charset: CidSet) -> CodePage {
    match charset {
        CidSet::Unknown => CodePage::DefAnsi,
        CidSet::Gb1 => CodePage::ChineseSimplified,
        CidSet::Cns1 => CodePage::ChineseTraditional,
        CidSet::Japan1 => CodePage::ShiftJis,
        CidSet::Korea1 => CodePage::Hangul,
        CidSet::Unicode => CodePage::Utf16Le,
    }
}

/// `UseCIDCharmap`
fn use_cid_charmap(face: &Face, coding: CidCoding) {
    let encoding = match coding {
        CidCoding::Gb => fxge::FontEncoding::Gb2312,
        CidCoding::Big5 => fxge::FontEncoding::Big5,
        CidCoding::Jis => fxge::FontEncoding::Sjis,
        CidCoding::Korea => fxge::FontEncoding::Johab,
        CidCoding::Unknown | CidCoding::Ucs2 | CidCoding::Cid | CidCoding::Utf16 => {
            fxge::FontEncoding::Unicode
        }
    };
    if !face.select_char_map(encoding)
        && !face.select_char_map(fxge::FontEncoding::Unicode)
        && face.get_char_map_count() != 0
    {
        face.set_char_map_by_index(0);
    }
}

/// `LoadMetricsArray`: reads the array `/W` (`N` is 1) or `/W2` (3): each
/// result is the first and the last CID of a range, and `N` numbers.
///
/// Differs from PDFium, unseen: ranges that no CID is in are not kept, and
/// for a CID that has an entry of its own no other is, as only the first one
/// is ever looked at. So a file cannot ask for more memory than its size
/// warrants by referring to one list many times.
fn load_metrics_array<const N: usize>(array: &Array) -> Vec<(i32, i32, [i32; N])> {
    let mut result = Vec::new();
    let mut seen = vec![false; 0x10000];
    let mut push = |low: i32, high: i32, values: [i32; N]| {
        if high < 0 || low > 0xffff || low > high {
            return;
        }
        if low == high && std::mem::replace(&mut seen[low as usize], true) {
            return;
        }
        result.push((low, high, values));
    };

    let mut width_status = 0;
    let mut cur_element = 0;
    let mut first_code = 0;
    let mut last_code = 0;
    let mut values = [0; N];
    for i in 0..array.size() {
        let Some(obj) = array.get_direct_object_at(i) else {
            continue;
        };

        if let Object::Array(obj_array) = &obj {
            if width_status != 1 {
                break;
            }
            width_status = 0;
            let size = i32::try_from(obj_array.size()).unwrap_or(i32::MAX);
            if first_code > i32::MAX - size {
                continue;
            }

            for j in (0..obj_array.size()).step_by(N) {
                let values = std::array::from_fn(|k| obj_array.get_integer_at(j + k));
                push(first_code, first_code, values);
                first_code += 1;
            }
        } else if width_status == 0 {
            first_code = obj.get_integer();
            width_status = 1;
        } else if width_status == 1 {
            last_code = obj.get_integer();
            width_status = 2;
            cur_element = 0;
        } else {
            values[cur_element] = obj.get_integer();
            cur_element += 1;
            if cur_element == N {
                push(first_code, last_code, values);
                width_status = 0;
            }
        }
    }
    result
}

/// `CPDF_CIDFont`
pub struct CidFont {
    base: FontBase,
    /// `cmap_`
    cmap: Arc<CMap>,
    /// `cid2unicode_map_`
    cid2unicode_map: Option<Cid2UnicodeMap>,
    /// `stream_acc_`: the `/CIDToGIDMap`, if it is a stream.
    stream_acc: Option<StreamAcc>,
    /// `ttg_subtable_`
    ttg_subtable: OnceCell<Option<CttGsubTable>>,
    font_type: CidFontType,
    /// `cid_is_gid_`
    cid_is_gid: bool,
    ansi_widths_fixed: bool,
    adobe_courier_std: bool,
    charset: CidSet,
    default_width: i16,
    default_vy: i16,
    default_w1: i16,
    width_list: Vec<LowHighVal>,
    vert_metrics: Vec<LowHighValXy>,
    char_bbox: [Cell<Rect>; 256],
}

impl CidFont {
    fn new(base: FontBase, cmap: Arc<CMap>) -> Self {
        CidFont {
            base,
            cmap,
            cid2unicode_map: None,
            stream_acc: None,
            ttg_subtable: OnceCell::new(),
            font_type: CidFontType::TrueType,
            cid_is_gid: false,
            ansi_widths_fixed: false,
            adobe_courier_std: false,
            charset: CidSet::Unknown,
            default_width: 1000,
            default_vy: 880,
            default_w1: -1000,
            width_list: Vec::new(),
            vert_metrics: Vec::new(),
            char_bbox: [const { Cell::new(Rect::new(-1, -1, -1, -1)) }; 256],
        }
    }

    /// `CPDF_CIDFont::Load`
    pub(crate) fn load(base: FontBase) -> Option<Self> {
        let font_dict = Rc::clone(&base.font_dict);
        if font_dict.get_byte_string_for("Subtype") == "TrueType" {
            return Some(Self::load_gb2312(base));
        }

        let fonts = font_dict.get_array_for("DescendantFonts")?;
        if fonts.size() != 1 {
            return None;
        }

        let cid_font_dict = fonts.get_dict_at(0)?;

        let font_globals = FontGlobals::get_instance();
        let cmap = match font_dict.get_direct_object_for("Encoding")? {
            Object::Stream(stream) => {
                let mut acc = StreamAcc::new(stream);
                acc.load_all_data_filtered();
                Arc::new(CMap::from_embedded_data(acc.get_span()))
            }
            Object::Name(name) => font_globals.get_predefined_cmap(name.get_string()),
            _ => return None,
        };

        let mut font = Self::new(base, cmap);
        font.base.base_font_name = cid_font_dict.get_byte_string_for("BaseFont");
        // PDFium also asks whether the font is embedded, but too early: the
        // answer is always no.
        font.adobe_courier_std = matches!(
            font.base.base_font_name.as_bytes(),
            b"CourierStd" | b"CourierStd-Bold" | b"CourierStd-BoldOblique" | b"CourierStd-Oblique"
        );

        let subtype = cid_font_dict.get_byte_string_for("Subtype");
        font.font_type = if subtype == "CIDFontType0" {
            CidFontType::Type1
        } else {
            CidFontType::TrueType
        };

        if let Some(font_desc) = cid_font_dict.get_dict_for("FontDescriptor") {
            let is_vert_writing = font.cmap.is_vert_writing();
            font.base.load_font_descriptor(&font_desc, is_vert_writing);
        }

        font.charset = font.cmap.get_charset();
        if font.charset == CidSet::Unknown
            && let Some(cid_info) = cid_font_dict.get_dict_for("CIDSystemInfo")
        {
            font.charset = CMapParser::charset_from_ordering(
                cid_info.get_byte_string_for("Ordering").as_bytes(),
            );
        }
        if font.charset != CidSet::Unknown {
            font.cid2unicode_map = Some(font_globals.get_cid2unicode_map(font.charset));
        }
        if let Some(face) = font.base.font.get_face() {
            if font.font_type == CidFontType::Type1 {
                face.select_char_map(fxge::FontEncoding::Unicode);
            } else {
                use_cid_charmap(face, font.cmap.get_coding());
            }
        }
        // Cut to 16 bits.
        font.default_width = cid_font_dict.get_integer_for_or("DW", 1000) as i16;
        if let Some(width_array) = cid_font_dict.get_array_for("W") {
            font.width_list = load_metrics_array(&width_array)
                .into_iter()
                .map(|(low, high, [val])| LowHighVal { low, high, val })
                .collect();
        }
        if !font.is_embedded() {
            font.load_subst_face();
        }

        match cid_font_dict.get_direct_object_for("CIDToGIDMap") {
            Some(Object::Stream(cmap_stream)) => {
                let mut stream_acc = StreamAcc::new(cmap_stream);
                stream_acc.load_all_data_filtered();
                font.stream_acc = Some(stream_acc);
            }
            Some(Object::Name(name)) => {
                font.cid_is_gid = font.is_embedded() && name.get_string() == "Identity";
            }
            _ => {}
        }

        check_font_metrics(&font);
        if font.is_vert_writing() {
            if let Some(width2_array) = cid_font_dict.get_array_for("W2") {
                font.vert_metrics = load_metrics_array(&width2_array)
                    .into_iter()
                    .map(|(low, high, [val, x, y])| LowHighValXy {
                        range: LowHighVal { low, high, val },
                        x,
                        y,
                    })
                    .collect();
            }

            if let Some(default_array) = cid_font_dict.get_array_for("DW2") {
                font.default_vy = default_array.get_integer_at(0) as i16;
                font.default_w1 = default_array.get_integer_at(1) as i16;
            }
        }

        if font.font_type == CidFontType::TrueType
            && font.is_embedded()
            && font
                .base
                .font
                .get_face()
                .is_some_and(|face| face.get_font_format() == "TrueType")
        {
            font.base.font.set_font_type(FontType::CidTrueType);
        }

        Some(font)
    }

    /// `CPDF_CIDFont::LoadGB2312`: a TrueType font with a Chinese name.
    fn load_gb2312(base: FontBase) -> Self {
        let font_globals = FontGlobals::get_instance();
        let cmap = font_globals.get_predefined_cmap("GBK-EUC-H");
        let mut font = Self::new(base, cmap);
        font.charset = CidSet::Gb1;
        font.cid2unicode_map = Some(font_globals.get_cid2unicode_map(font.charset));
        if let Some(font_desc) = font.base.font_dict.get_dict_for("FontDescriptor") {
            font.base.load_font_descriptor(&font_desc, false);
        }
        if !font.is_embedded() {
            font.load_subst_face();
        }
        check_font_metrics(&font);
        font.ansi_widths_fixed = true;
        font
    }

    /// `CPDF_CIDFont::LoadSubstFace`
    fn load_subst_face(&mut self) {
        let is_vert_writing = self.is_vert_writing();
        let base = &mut self.base;
        base.font.load_subst_face(
            &base.font_mgr,
            &base.base_font_name,
            self.font_type == CidFontType::TrueType,
            base.flags,
            base.stem_v.checked_mul(5).unwrap_or(FONT_WEIGHT_NORMAL),
            base.italic_angle,
            charset_code_page(self.charset),
            is_vert_writing,
        );
    }

    /// `CIDTransformToFloat`
    pub fn cid_transform_to_float(ch: u8) -> f32 {
        let ch = i32::from(ch);
        (if ch < 128 { ch } else { ch - 255 }) as f32 * (1.0 / 127.0)
    }

    /// `CIDFromCharCode`
    pub fn cid_from_char_code(&self, charcode: u32) -> u16 {
        self.cmap.cid_from_char_code(charcode)
    }

    /// `GetCIDTransform`: how to change the horizontal glyph of a CID for
    /// vertical writing. Only for fonts of Adobe-Japan1 that are not
    /// embedded.
    pub fn get_cid_transform(&self, cid: u16) -> Option<&'static CidTransform> {
        if self.charset != CidSet::Japan1 || self.is_embedded() {
            return None;
        }
        JAPAN1_VERTICAL_CIDS
            .binary_search_by_key(&cid, |transform| transform.cid)
            .ok()
            .map(|index| &JAPAN1_VERTICAL_CIDS[index])
    }

    /// `GetVertWidth`: how far a character in vertical writing goes, as a
    /// rule down and so negative, in thousandths of an em.
    pub fn get_vert_width(&self, cid: u16) -> i16 {
        self.vert_metrics
            .iter()
            .find(|metric| metric.range.is_metric_for_cid(cid))
            .map_or(self.default_w1, |metric| metric.range.val as i16)
    }

    /// `GetVertOrigin`: the origin of a character in vertical writing, from
    /// its origin in horizontal writing, in thousandths of an em.
    pub fn get_vert_origin(&self, cid: u16) -> Point16 {
        if let Some(metric) = self
            .vert_metrics
            .iter()
            .find(|metric| metric.range.is_metric_for_cid(cid))
        {
            return Point16::new(metric.x as i16, metric.y as i16);
        }
        Point16::new((self.get_width(cid) / 2) as i16, self.default_vy)
    }

    /// The width of a CID in `/W` or `/DW`.
    fn get_width(&self, cid: u16) -> i32 {
        self.width_list
            .iter()
            .find(|metric| metric.is_metric_for_cid(cid))
            .map_or(self.default_width.into(), |metric| metric.val)
    }

    /// `GetCharSize`: the number of bytes of a character code in a string.
    pub fn get_char_size(&self, charcode: u32) -> usize {
        self.cmap.get_char_size(charcode)
    }

    /// `cid2unicode_map_ && cid2unicode_map_->IsLoaded()`
    fn loaded_cid2unicode_map(&self) -> Option<Cid2UnicodeMap> {
        self.cid2unicode_map.filter(Cid2UnicodeMap::is_loaded)
    }

    /// `CPDF_CIDFont::GetUnicodeFromCharCode`: 0 if there is none.
    fn get_unicode_from_char_code(&self, charcode: u32) -> u32 {
        match self.cmap.get_coding() {
            CidCoding::Ucs2 | CidCoding::Utf16 => return charcode,
            CidCoding::Cid => {
                return self
                    .loaded_cid2unicode_map()
                    .map_or(0, |map| map.unicode_from_cid(charcode as u16));
            }
            _ => {}
        }
        if self.cmap.is_loaded()
            && let Some(map) = self.loaded_cid2unicode_map()
        {
            return map.unicode_from_cid(self.cid_from_char_code(charcode));
        }

        match (self.cmap.get_embed_map(), self.cmap.get_charset().charset()) {
            (Some(embed_map), Some(charset)) => {
                cmaps::embedded_unicode_from_charcode(embed_map, charset, charcode).into()
            }
            _ => 0,
        }
    }

    /// `CPDF_CIDFont::GetGlyphIndex`
    fn get_glyph_index(&self, unicode: u32) -> (u32, bool) {
        let index = self.base.font.get_char_index(unicode);
        if unicode == BOX_DRAWINGS_LIGHT_VERICAL.into() {
            return (index, false);
        }

        if index == 0 || !self.is_vert_writing() {
            return (index, false);
        }

        let ttg_subtable = self
            .ttg_subtable
            .get_or_init(|| self.base.font.parse_gsub_table());
        // `GetVerticalGlyph`
        match ttg_subtable
            .as_ref()
            .map_or(0, |table| table.get_vertical_glyph(index))
        {
            0 => (index, false),
            vindex => (vindex, true),
        }
    }

    /// The part of `GlyphFromCharCode` for a font of which the program is
    /// not there, if nothing is known of the character: the code is taken
    /// for the glyph, but for Adobe's CourierStd, whose CIDs are known.
    fn glyph_without_unicode(&self, mut charcode: u32) -> u32 {
        let glyph_from_code = |charcode| match charcode {
            0 => Face::INVALID_GLYPH_INDEX,
            charcode => charcode,
        };
        if !self.adobe_courier_std {
            return glyph_from_code(charcode);
        }

        charcode = charcode.wrapping_add(31);
        let font = &self.base.font;
        let base_encoding = match font.get_face() {
            Some(face) if use_tt_charmap_unicode(face) => FontEncoding::WinAnsi,
            Some(face) if use_tt_charmap(face, MAC_ROMAN_CHAR_MAP) => FontEncoding::MacRoman,
            _ => FontEncoding::Standard,
        };
        let Some(name) = get_adobe_char_name(base_encoding, &[], charcode) else {
            return glyph_from_code(charcode);
        };

        // Cut to 16 bits.
        let name_unicode = u32::from(unicode_from_adobe_name(name) as u16);
        if name_unicode == 0 {
            return glyph_from_code(charcode);
        }

        let index = match base_encoding {
            FontEncoding::Standard => return font.get_char_index(name_unicode),
            FontEncoding::WinAnsi => font.get_char_index(name_unicode),
            _ => {
                let maccode = char_code_from_unicode_for_encoding(
                    fxge::FontEncoding::AppleRoman,
                    name_unicode,
                );
                if maccode != 0 {
                    font.get_char_index(maccode)
                } else {
                    font.get_name_index(name)
                }
            }
        };
        if index == 0 {
            return glyph_from_code(charcode);
        }
        index
    }

    /// The part of `GlyphFromCharCode` for a font of which the program is
    /// not there.
    fn glyph_from_subst_font(&self, charcode: u32) -> (u32, bool) {
        let cid = self.cid_from_char_code(charcode);
        // `cid_is_gid_` is only ever true for embedded fonts, which are not
        // handled here.
        if self.cid_is_gid {
            return (cid.into(), false);
        }

        let mut unicode = 0;
        if cid != 0
            && let Some(map) = self.loaded_cid2unicode_map()
        {
            unicode = map.unicode_from_cid(cid);
        }
        if unicode == 0 {
            unicode = self.get_unicode_from_char_code(charcode);
        }
        if unicode == 0 {
            let unicode_str = self.unicode_from_char_code(charcode);
            unicode = unicode_str.first().copied().unwrap_or(0);
        }
        if unicode == 0 {
            return (self.glyph_without_unicode(charcode), false);
        }
        if self.charset == CidSet::Japan1 {
            if unicode == '\\'.into() {
                unicode = '/'.into();
            } else if unicode == 0xa5 {
                unicode = 0x5c;
            }
        }

        let Some(face) = self.base.font.get_face() else {
            return (unicode, false);
        };

        let num_charmaps = face.get_char_map_count();
        if num_charmaps == 0 {
            return (unicode, false);
        }
        if !face.select_char_map(fxge::FontEncoding::Unicode) {
            let found = (0..num_charmaps).find_map(|i| {
                let code = char_code_from_unicode_for_encoding(
                    face.get_char_map_encoding_by_index(i),
                    charcode,
                );
                (code != 0).then_some((i, code))
            });
            let (index, code) = found.unwrap_or((0, charcode));
            face.set_char_map_by_index(index);
            unicode = code;
        }
        match self.get_glyph_index(unicode) {
            (0, vert_glyph) => (Face::INVALID_GLYPH_INDEX, vert_glyph),
            glyph => glyph,
        }
    }
}

impl FontImpl for CidFont {
    fn base(&self) -> &FontBase {
        &self.base
    }

    /// `CPDF_CIDFont::IsVertWriting`
    fn is_vert_writing(&self) -> bool {
        self.cmap.is_vert_writing()
    }

    /// `CPDF_CIDFont::IsUnicodeCompatible`
    fn is_unicode_compatible(&self) -> bool {
        (self.loaded_cid2unicode_map().is_some() && self.cmap.is_loaded())
            || self.cmap.get_coding() != CidCoding::Unknown
    }

    /// `CPDF_CIDFont::GetNextChar`
    fn get_next_char(&self, string: &[u8], offset: &mut usize) -> u32 {
        self.cmap.get_next_char(string, offset)
    }

    /// `CPDF_CIDFont::CountChar`
    fn count_char(&self, string: &[u8]) -> usize {
        self.cmap.count_char(string)
    }

    /// `CPDF_CIDFont::AppendChar`
    fn append_char(&self, str: &mut ByteString, charcode: u32) {
        self.cmap.append_char(str, charcode);
    }

    /// `CPDF_CIDFont::GlyphFromCharCode`
    fn glyph_from_char_code(&self, charcode: u32) -> (u32, bool) {
        if !self.is_embedded() && (self.stream_acc.is_none() || self.cid2unicode_map.is_some()) {
            return self.glyph_from_subst_font(charcode);
        }

        let Some(face) = self.base.font.get_face() else {
            return (Face::INVALID_GLYPH_INDEX, false);
        };

        let cid = self.cid_from_char_code(charcode);
        let Some(stream_acc) = &self.stream_acc else {
            // The font is embedded.
            if self.font_type == CidFontType::Type1
                || self.cmap.is_direct_charcode_to_cid_table_is_empty()
                || self.cmap.get_coding() == CidCoding::Unknown
            {
                return (cid.into(), false);
            }

            let Some(charmap) = face.get_current_char_map_encoding() else {
                return (cid.into(), false);
            };

            if charmap != fxge::FontEncoding::Unicode {
                return self.get_glyph_index(charcode);
            }
            return match self.unicode_from_char_code(charcode).first() {
                None => (Face::INVALID_GLYPH_INDEX, false),
                Some(&unicode) => self.get_glyph_index(unicode),
            };
        };
        let byte_pos = usize::from(cid) * 2;
        let glyph = match stream_acc.get_span().get(byte_pos..byte_pos + 2) {
            Some(&[high, low]) => u16::from_be_bytes([high, low]).into(),
            _ => Face::INVALID_GLYPH_INDEX,
        };
        (glyph, false)
    }

    /// `CPDF_CIDFont::UnicodeFromCharCode`
    fn unicode_from_char_code(&self, charcode: u32) -> Vec<u32> {
        let str = self.base.unicode_from_char_code(charcode);
        if !str.is_empty() {
            return str;
        }
        match self.get_unicode_from_char_code(charcode) {
            0 => Vec::new(),
            unicode => vec![unicode],
        }
    }

    /// `CPDF_CIDFont::CharCodeFromUnicode`
    fn char_code_from_unicode(&self, unicode: u32) -> Option<u32> {
        if let Some(charcode) = self.base.char_code_from_unicode(unicode) {
            return Some(charcode);
        }

        match self.cmap.get_coding() {
            CidCoding::Unknown => return None,
            CidCoding::Ucs2 | CidCoding::Utf16 => {
                return (unicode <= 0xffff).then_some(unicode);
            }
            CidCoding::Cid => {
                let map = self.loaded_cid2unicode_map()?;
                return (0..=u16::MAX)
                    .find(|&cid| map.unicode_from_cid(cid) == unicode)
                    .map(u32::from)
                    .or((unicode < 0x80).then_some(unicode));
            }
            _ => {}
        }

        if unicode < 0x80 {
            return Some(unicode);
        }
        cmaps::embedded_charcode_from_unicode(
            self.cmap.get_embed_map()?,
            self.cmap.get_charset().charset()?,
            unicode,
        )
    }

    /// `CPDF_CIDFont::GetCharWidth`
    fn get_char_width(&self, charcode: u32) -> i32 {
        if charcode < 0x80 && self.ansi_widths_fixed {
            return if (32..127).contains(&charcode) {
                500
            } else {
                0
            };
        }
        self.get_width(self.cid_from_char_code(charcode))
    }

    /// `CPDF_CIDFont::GetCharBBox`
    fn get_char_bbox(&self, charcode: u32) -> Rect {
        let cached = self.char_bbox.get(charcode as usize);
        if let Some(cached) = cached
            && cached.get().right != -1
        {
            return cached.get();
        }
        let (glyph_index, vert) = self.glyph_from_char_code(charcode);
        let mut rect = self
            .base
            .font
            .get_char_bbox(glyph_index)
            .unwrap_or_default();
        if !self.is_embedded() && self.charset == CidSet::Japan1 {
            let cid = self.cid_from_char_code(charcode);
            if let Some(transform) = self.get_cid_transform(cid)
                && !vert
            {
                let to_float = Self::cid_transform_to_float;
                let matrix = Matrix::new(
                    to_float(transform.a),
                    to_float(transform.b),
                    to_float(transform.c),
                    to_float(transform.d),
                    to_float(transform.e) * 1000.0,
                    to_float(transform.f) * 1000.0,
                );
                rect = matrix
                    .transform_rect(&FloatRect::from_rect(&rect))
                    .get_outer_rect();
            }
        }
        if let Some(cached) = cached {
            cached.set(rect);
        }
        rect
    }
}

#[cfg(test)]
#[path = "cid_font_tests.rs"]
mod tests;
