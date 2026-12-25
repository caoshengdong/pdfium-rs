// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// The questions are those of core/fxge/cfx_face.h and cfx_face.cpp; the
// answers are not a port. Where PDFium asks FreeType, this file answers
// from the font itself, in the units and with the conventions FreeType
// has, so that `CFX_Face` can be ported on top of it line by line.

//! `Face`: one font of a font file.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::ops::Deref;
use std::rc::Rc;

use fxcrt::{ByteString, Rect};

use crate::cff::CffFont;
use crate::cff2::Cff2Font;
use crate::fixed::{div_fix, mul_fix};
use crate::interp::{DropOutMode, Hinter, SizeMetrics};
use crate::outline::{BBox, FixedMatrix, Outline};
use crate::psnames::{UnicodeFromName, UnicodeMap};
use crate::pstables::{expert_encoding_name, standard_encoding_name};
use crate::sfnt::{self, LoadedGlyph, Sfnt, tag};
use crate::type1::{EncodingType, Type1Font};

/// `kPlatformAppleUnicode`
pub const PLATFORM_APPLE_UNICODE: u16 = 0;
/// `kPlatformMac`
pub const PLATFORM_MAC: u16 = 1;
/// `kPlatformIso`
pub const PLATFORM_ISO: u16 = 2;
/// `kPlatformWindows`
pub const PLATFORM_WINDOWS: u16 = 3;
/// `kPlatformCustom`
pub const PLATFORM_CUSTOM: u16 = 4;
/// `kPlatformAdobe`: FreeType's platform for the encodings of Type 1 and CFF
/// fonts.
pub const PLATFORM_ADOBE: u16 = 7;
/// `kMacEncodingRoman`
pub const MAC_ENCODING_ROMAN: u16 = 0;
/// `kWindowsEncodingSymbol`
pub const WINDOWS_ENCODING_SYMBOL: u16 = 0;
/// `kWindowsEncodingUnicode`
pub const WINDOWS_ENCODING_UNICODE: u16 = 1;
/// `kWindowsEncodingSjis`
pub const WINDOWS_ENCODING_SJIS: u16 = 2;
/// `kWindowsEncodingPrc`
pub const WINDOWS_ENCODING_PRC: u16 = 3;
/// `kWindowsEncodingBig5`
pub const WINDOWS_ENCODING_BIG5: u16 = 4;
/// `kWindowsEncodingWansung`
pub const WINDOWS_ENCODING_WANSUNG: u16 = 5;
/// `kWindowsEncodingJohab`
pub const WINDOWS_ENCODING_JOHAB: u16 = 6;
/// `kWindowsEncodingUcs4`
pub const WINDOWS_ENCODING_UCS4: u16 = 10;
/// `kAdobeEncodingStandard`
pub const ADOBE_ENCODING_STANDARD: u16 = 0;
/// `kAdobeEncodingExpert`
pub const ADOBE_ENCODING_EXPERT: u16 = 1;
/// `kAdobeEncodingCustom`
pub const ADOBE_ENCODING_CUSTOM: u16 = 2;
/// `kAdobeEncodingLatin1`
pub const ADOBE_ENCODING_LATIN1: u16 = 3;

/// `kThousandthMinInt`
const THOUSANDTH_MIN_INT: i64 = (i32::MIN / 1000) as i64;
/// `kThousandthMaxInt`
const THOUSANDTH_MAX_INT: i64 = (i32::MAX / 1000) as i64;
/// `kMaxRectTop`: the boundary to avoid integer overflow when adding 1/64th
/// of the value.
const MAX_RECT_TOP: i32 = 2114445437;

/// `fxge::FontEncoding`: the encoding of a character map, as FreeType names
/// it (`FT_Encoding`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontEncoding {
    AdobeCustom,
    AdobeExpert,
    AdobeStandard,
    AppleRoman,
    Big5,
    Gb2312,
    Johab,
    Latin1,
    None,
    OldLatin2,
    Sjis,
    Symbol,
    Unicode,
    Wansung,
}

/// `CFX_Face::CharMapIdPair`: the platform and encoding of a character map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CharMapIdPair {
    pub platform_id: u16,
    pub encoding_id: u16,
}

impl CharMapIdPair {
    /// `kMacRomanCharMapIdPair`
    pub const MAC_ROMAN: Self = Self { platform_id: PLATFORM_MAC, encoding_id: MAC_ENCODING_ROMAN };
    /// `kWindowsSymbolCharMapIdPair`
    pub const WINDOWS_SYMBOL: Self = Self { platform_id: PLATFORM_WINDOWS, encoding_id: WINDOWS_ENCODING_SYMBOL };
    /// `kWindowsUnicodeCharMapIdPair`
    pub const WINDOWS_UNICODE: Self = Self { platform_id: PLATFORM_WINDOWS, encoding_id: WINDOWS_ENCODING_UNICODE };
}

/// `CharCodeAndIndex`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CharCodeAndIndex {
    pub char_code: u32,
    pub glyph_index: u32,
}

/// What `FT_Get_Font_Format` tells apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontFormat {
    TrueType,
    Type1,
    Cff,
}

impl FontFormat {
    /// The name FreeType gives the format.
    pub fn as_str(self) -> &'static str {
        match self {
            FontFormat::TrueType => "TrueType",
            FontFormat::Type1 => "Type 1",
            FontFormat::Cff => "CFF",
        }
    }
}

/// `FT_Glyph_Metrics`, the horizontal ones: in font units for a glyph
/// loaded without scaling, in 26.6 pixels otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlyphMetrics {
    pub width: i64,
    pub height: i64,
    pub hori_bearing_x: i64,
    pub hori_bearing_y: i64,
    pub hori_advance: i64,
}

impl GlyphMetrics {
    /// `ft_glyphslot_grid_fit_metrics`: the box grows to whole pixels, the
    /// advance is rounded.
    fn fit_to_grid(&mut self) {
        let right = self.hori_bearing_x.saturating_add(self.width).saturating_add(63) & !63;
        let bottom = self.hori_bearing_y.saturating_sub(self.height) & !63;
        self.hori_bearing_x &= !63;
        self.hori_bearing_y = self.hori_bearing_y.saturating_add(63) & !63;
        self.width = right.saturating_sub(self.hori_bearing_x);
        self.height = self.hori_bearing_y.saturating_sub(bottom);
        self.hori_advance = self.hori_advance.saturating_add(32) & !63;
    }
}

/// A loaded glyph: what PDFium reads in `FT_GlyphSlotRec`.
#[derive(Clone, Debug, Default)]
pub struct Glyph {
    pub metrics: GlyphMetrics,
    /// Points with y going up, in the units of the metrics.
    pub outline: Outline,
    /// `FT_OUTLINE_OVERLAP`: the font says that contours of the glyph
    /// overlap, and FreeType draws it with more care for that.
    pub has_overlaps: bool,
    /// How a monochrome bitmap keeps thin strokes, for each contour of the
    /// outline. Empty for a glyph that was not hinted: then it is
    /// [`DropOutMode::Simple`].
    pub drop_out_modes: Vec<DropOutMode>,
}

/// An axis of a multiple master font, as `FT_Var_Axis` has it: 16.16
/// design coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MmAxis {
    pub name: ByteString,
    pub minimum: i64,
    pub def: i64,
    pub maximum: i64,
}

/// `FT_MM_Var` of a multiple master Type 1 font.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MmVar {
    pub num_designs: u32,
    pub axis: Vec<MmAxis>,
}

/// The `OS/2` table, the fields PDFium reads (`TT_OS2`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Os2 {
    pub version: u16,
    pub us_weight_class: u16,
    pub fs_type: u16,
    pub fs_selection: u16,
    pub panose: [u8; 10],
    pub ul_unicode_range: [u32; 4],
    pub ul_code_page_range: [u32; 2],
}

/// The bytes of a font file, kept alive by the face.
#[derive(Clone, Debug)]
pub enum FaceData {
    Static(&'static [u8]),
    Shared(Rc<[u8]>),
    Owned(Vec<u8>),
}

impl Deref for FaceData {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            FaceData::Static(d) => d,
            FaceData::Shared(d) => d,
            FaceData::Owned(d) => d,
        }
    }
}

impl From<&'static [u8]> for FaceData {
    fn from(d: &'static [u8]) -> Self {
        FaceData::Static(d)
    }
}

impl From<Rc<[u8]>> for FaceData {
    fn from(d: Rc<[u8]>) -> Self {
        FaceData::Shared(d)
    }
}

impl From<Vec<u8>> for FaceData {
    fn from(d: Vec<u8>) -> Self {
        FaceData::Owned(d)
    }
}

/// `NormalizeFontMetric`: scales a font metric down by the font's `upem` to
/// thousandths of an em, rounding to nearest.
pub fn normalize_font_metric(value: i64, upem: u16) -> i32 {
    if upem == 0 {
        return value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    }
    let scaled_value = (value as f64 * 1000.0 + f64::from(upem / 2)) / f64::from(upem);
    scaled_value as i32
}

fn saturate(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// `ScaledFXRectFromFTPos`, saturating where PDFium would stop the process.
fn scaled_rect(left: i64, top: i64, right: i64, bottom: i64, x_scale: i64, y_scale: i64) -> Rect {
    if x_scale == 0 || y_scale == 0 {
        return Rect::new(saturate(left), saturate(top), saturate(right), saturate(bottom));
    }
    Rect::new(
        saturate(left.saturating_mul(1000) / x_scale),
        saturate(top.saturating_mul(1000) / y_scale),
        saturate(right.saturating_mul(1000) / x_scale),
        saturate(bottom.saturating_mul(1000) / y_scale),
    )
}

/// The font program behind a face.
enum Program {
    /// Outlines in `glyf`, or none at all.
    TrueType,
    /// A CFF font, at `start..end` of the data.
    Cff { font: Box<CffFont>, start: usize, end: usize },
    /// A CFF2 font in an OpenType font, at `start..end` of the data.
    Cff2 { font: Box<Cff2Font>, start: usize, end: usize },
    Type1(Box<Type1Font>),
}

enum CharMapKind {
    /// A subtable of `cmap`.
    Sfnt(sfnt::CharMap),
    /// Made from the names of the glyphs.
    Unicode(Rc<UnicodeMap>),
    /// The glyph of each of 256 codes.
    Table(Box<[u16; 256]>),
    /// The encoding array of a Type 1 font: the glyph of each code below
    /// `count`.
    Custom { count: u32, indices: Vec<u16> },
}

struct CharMapRec {
    platform_id: u16,
    encoding_id: u16,
    encoding: FontEncoding,
    kind: CharMapKind,
}

/// One font of a font file: what PDFium knows as `FT_Face` behind
/// `CFX_Face`.
///
/// Lengths are in font units unless a method says otherwise, and y goes up.
pub struct Face {
    data: FaceData,
    program: Program,
    sfnt: Option<Sfnt>,
    num_faces: u32,
    is_scalable: bool,
    is_fixed_width: bool,
    has_glyph_names: bool,
    is_tricky: bool,
    is_bold: bool,
    is_italic: bool,
    is_cid_keyed: bool,
    is_variable: bool,
    family_name: Option<Vec<u8>>,
    style_name: Option<Vec<u8>>,
    postscript_name: Option<Vec<u8>>,
    units_per_em: u16,
    ascender: i16,
    descender: i16,
    height: i16,
    underline_position: i16,
    underline_thickness: i16,
    bbox: BBox,
    num_glyphs: u32,
    charmaps: Vec<CharMapRec>,
    charmap: Cell<Option<usize>>,
    /// The weight vector of a multiple master font, 16.16.
    weight_vector: RefCell<Vec<i32>>,
    name_indices: OnceCell<HashMap<Vec<u8>, u32>>,
    /// The instructions of a TrueType font, once they were needed, at the
    /// last size they were needed for.
    hinter: RefCell<Option<Hinter>>,
}

/// `sfnt_load_face`: a font without a Unicode or symbol character map gets
/// one made from the glyph names of its `post` table.
fn makes_charmap_from_names(font: &Sfnt) -> bool {
    font.has_head
        && font.post.is_some_and(|p| p.format != 0x0003_0000)
        && !font.charmaps.iter().any(|cmap| {
            matches!(sfnt_encoding(cmap.platform_id, cmap.encoding_id), FontEncoding::Unicode | FontEncoding::Symbol)
        })
}

/// `sfnt_find_encoding`
fn sfnt_encoding(platform_id: u16, encoding_id: u16) -> FontEncoding {
    match (platform_id, encoding_id) {
        (PLATFORM_ISO, _) | (PLATFORM_APPLE_UNICODE, _) => FontEncoding::Unicode,
        (PLATFORM_MAC, MAC_ENCODING_ROMAN) => FontEncoding::AppleRoman,
        (PLATFORM_WINDOWS, WINDOWS_ENCODING_SYMBOL) => FontEncoding::Symbol,
        (PLATFORM_WINDOWS, WINDOWS_ENCODING_UCS4 | WINDOWS_ENCODING_UNICODE) => FontEncoding::Unicode,
        (PLATFORM_WINDOWS, WINDOWS_ENCODING_SJIS) => FontEncoding::Sjis,
        (PLATFORM_WINDOWS, WINDOWS_ENCODING_PRC) => FontEncoding::Gb2312,
        (PLATFORM_WINDOWS, WINDOWS_ENCODING_BIG5) => FontEncoding::Big5,
        (PLATFORM_WINDOWS, WINDOWS_ENCODING_WANSUNG) => FontEncoding::Wansung,
        (PLATFORM_WINDOWS, WINDOWS_ENCODING_JOHAB) => FontEncoding::Johab,
        _ => FontEncoding::None,
    }
}

/// `tt_check_trickyness_family`: fonts that cannot be shown without their
/// hinting instructions, by family name.
fn is_tricky_family(name: &[u8]) -> bool {
    const TRICK_NAMES: [&[u8]; 20] = [
        b"cpop",
        b"DFGirl-W6-WIN-BF",
        b"DFGothic-EB",
        b"DFGyoSho-Lt",
        b"DFHei",
        b"DFHSGothic-W5",
        b"DFHSMincho-W3",
        b"DFHSMincho-W7",
        b"DFKaiSho-SB",
        b"DFKaiShu",
        b"DFKai-SB",
        b"DFMing",
        b"DLC",
        b"HuaTianKaiTi?",
        b"HuaTianSongTi?",
        b"Ming(for ISO10646)",
        b"MingLiU",
        b"MingMedium",
        b"PMingLiU",
        b"MingLi43",
    ];
    TRICK_NAMES.iter().any(|t| name.windows(t.len()).any(|w| w == *t))
}

/// Takes `XXXXXX+` prefixes of subsetted fonts away.
fn remove_subset_prefix(name: &mut Vec<u8>) {
    while name.len() >= 7 && name[6] == b'+' && name[..6].iter().all(u8::is_ascii_uppercase) {
        name.drain(..7);
    }
}

/// Takes the style away from the end of a family name.
fn remove_style(family_name: &mut Vec<u8>, style_name: &[u8]) {
    if family_name.len() > style_name.len() && family_name.ends_with(style_name) {
        // The characters between the real family name and the style go,
        // too.
        let mut idx = family_name.len() as isize - style_name.len() as isize - 1;
        while idx > 0 && matches!(family_name[idx as usize], b'-' | b' ' | b'_' | b'+') {
            idx -= 1;
        }
        if idx > 0 {
            family_name.truncate(idx as usize + 1);
        }
    }
}

fn c_str(s: &[u8]) -> &[u8] {
    s.split(|&b| b == 0).next().unwrap_or(&[])
}

/// What the three kinds of font file set differently.
struct Root {
    program: Program,
    sfnt: Option<Sfnt>,
    num_faces: u32,
    is_scalable: bool,
    is_fixed_width: bool,
    has_glyph_names: bool,
    is_tricky: bool,
    is_bold: bool,
    is_italic: bool,
    is_cid_keyed: bool,
    is_variable: bool,
    family_name: Option<Vec<u8>>,
    style_name: Option<Vec<u8>>,
    postscript_name: Option<Vec<u8>>,
    units_per_em: u16,
    ascender: i16,
    descender: i16,
    height: i16,
    underline_position: i16,
    underline_thickness: i16,
    bbox: BBox,
    num_glyphs: u32,
    weight_vector: Vec<i32>,
}

impl Root {
    fn new(program: Program) -> Root {
        Root {
            program,
            sfnt: None,
            num_faces: 1,
            is_scalable: false,
            is_fixed_width: false,
            has_glyph_names: false,
            is_tricky: false,
            is_bold: false,
            is_italic: false,
            is_cid_keyed: false,
            is_variable: false,
            family_name: None,
            style_name: None,
            postscript_name: None,
            units_per_em: 0,
            ascender: 0,
            descender: 0,
            height: 0,
            underline_position: 0,
            underline_thickness: 0,
            bbox: BBox::default(),
            num_glyphs: 0,
            weight_vector: Vec::new(),
        }
    }
}

impl Face {
    /// `CFX_Face::New`: opens font `face_index` of a font file, as
    /// `FT_New_Memory_Face` does. `None` if the data is not a font this
    /// crate reads.
    ///
    /// `unicode_from_name` gives the character a glyph name stands for; it
    /// is what the Unicode character map of a Type 1 or CFF font is made
    /// with. PDFium's own is `FXFT_unicode_from_adobe_name`, ported in the
    /// `fontdata` crate as `fxft_unicode_from_adobe_name`.
    pub fn new(data: impl Into<FaceData>, face_index: u32, unicode_from_name: UnicodeFromName) -> Option<Face> {
        let data = data.into();
        // The high bits of FreeType's face index choose a named instance
        // of a variable font, of which there are none here.
        let face_index = face_index & 0xFFFF;
        let d: &[u8] = &data;
        let first_tag = d.get(..4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
        let is_sfnt = matches!(
            first_tag,
            Some(0x0001_0000 | 0x0002_0000 | sfnt::TAG_OTTO | sfnt::TAG_TRUE | sfnt::TAG_TTCF | sfnt::TAG_A5KBD | sfnt::TAG_A5LST)
        );
        let mut root = if is_sfnt {
            Self::open_sfnt(d, face_index)?
        } else if let Some(font) = (face_index == 0).then(|| Type1Font::parse(d)).flatten() {
            Self::open_type1(font)
        } else {
            let font = CffFont::parse(d, face_index, true, 0)?;
            Self::open_cff(d, font, 0, d.len(), false)
        };

        // `ft_open_face_internal`: a height below zero is taken for a
        // mistake of sign.
        if root.is_scalable && root.height < 0 {
            root.height = root.height.wrapping_neg();
        }

        let charmaps = Self::build_charmaps(d, &mut root, unicode_from_name);
        let weight_vector = std::mem::take(&mut root.weight_vector);
        let face = Face {
            program: root.program,
            sfnt: root.sfnt,
            num_faces: root.num_faces,
            is_scalable: root.is_scalable,
            is_fixed_width: root.is_fixed_width,
            has_glyph_names: root.has_glyph_names,
            is_tricky: root.is_tricky,
            is_bold: root.is_bold,
            is_italic: root.is_italic,
            is_cid_keyed: root.is_cid_keyed,
            is_variable: root.is_variable,
            family_name: root.family_name,
            style_name: root.style_name,
            postscript_name: root.postscript_name,
            units_per_em: root.units_per_em,
            ascender: root.ascender,
            descender: root.descender,
            height: root.height,
            underline_position: root.underline_position,
            underline_thickness: root.underline_thickness,
            bbox: root.bbox,
            num_glyphs: root.num_glyphs,
            charmaps,
            charmap: Cell::new(None),
            weight_vector: RefCell::new(weight_vector),
            name_indices: OnceCell::new(),
            hinter: RefCell::new(None),
            data,
        };
        // The Unicode character map is selected by default.
        face.charmap.set(face.find_unicode_charmap());
        Some(face)
    }

    /// `sfnt_load_face` for the fields of the face, then what the TrueType
    /// or the CFF driver adds.
    fn open_sfnt(d: &[u8], face_index: u32) -> Option<Root> {
        let mut font = Sfnt::parse(d, face_index)?;
        let is_otto = font.format_tag == sfnt::TAG_OTTO;
        if !is_otto
            && !matches!(font.format_tag, 0x0001_0000 | 0x0002_0000 | sfnt::TAG_TRUE | sfnt::TAG_A5KBD | sfnt::TAG_A5LST)
        {
            return None;
        }

        // An OpenType font with PostScript outlines needs its CFF table.
        let mut cff: Option<(CffFont, usize, usize)> = None;
        let mut cff2: Option<(Cff2Font, usize, usize)> = None;
        if is_otto {
            if let Some((offset, len)) = font.table(tag(b"CFF2")) {
                d.get(offset..offset + len)?;
                cff2 = Some((Cff2Font::parse(d.get(offset..)?)?, offset, d.len()));
            } else {
                let (offset, len) = font.table(tag(b"CFF "))?;
                // The offsets in a table may lead beyond its end.
                let table = d.get(offset..offset + len).and_then(|_| d.get(offset..))?;
                let parsed = CffFont::parse(table, 0, !font.has_head, u32::from(font.head.units_per_em))?;
                // More than one font in the table of an sfnt is not valid.
                if font.has_head && parsed.num_faces > 1 {
                    return None;
                }
                cff = Some((parsed, offset, d.len()));
            }
            if !font.has_head {
                // An "SVG CEF" font: a CFF font with the character maps of
                // an sfnt.
                let (parsed, start, end) = cff?;
                let mut root = Self::open_cff(d.get(start..end)?, parsed, start, end, true);
                root.num_faces = font.num_faces;
                root.sfnt = Some(font);
                return Some(root);
            }
        }

        let has_outline =
            font.has_table(tag(b"glyf")) || font.has_table(tag(b"CFF ")) || font.has_table(tag(b"CFF2"));
        // A font with neither bitmaps nor outlines is scalable: it has only
        // empty glyphs.
        let has_strikes = font.has_table(tag(b"sbix"))
            || ((font.has_table(tag(b"EBLC")) || font.has_table(tag(b"bloc")) || font.has_table(tag(b"CBLC")))
                && (font.has_table(tag(b"EBDT")) || font.has_table(tag(b"bdat")) || font.has_table(tag(b"CBDT"))));
        // The outlines of a font with an `sbix` table are to be drawn
        // under its bitmaps; FreeType does not call such a font scalable,
        // though it reads its metrics.
        let sbix_strikes = font
            .table_data(d, tag(b"sbix"))
            .filter(|_| {
                !(font.has_table(tag(b"CBLC")) || font.has_table(tag(b"EBLC")) || font.has_table(tag(b"bloc")))
            })
            .and_then(|t| t.get(4..8))
            .is_some_and(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) > 0);
        let is_scalable = (has_outline && !sbix_strikes) || !has_strikes;

        let mut root = Root::new(Program::TrueType);
        root.num_faces = font.num_faces;
        root.is_scalable = is_scalable;
        root.has_glyph_names = font.post.is_some_and(|p| p.format != 0x0003_0000);
        root.is_fixed_width = font.post.is_some_and(|p| p.is_fixed_pitch != 0);
        root.is_variable = font.is_variable(d);
        match font.os2 {
            Some(os2) if has_outline => {
                // Bit 9 says oblique, bit 0 italic, bit 5 bold.
                root.is_italic = os2.fs_selection & (512 | 1) != 0;
                root.is_bold = os2.fs_selection & 32 != 0;
            }
            _ => {
                // An old Mac font: the header field.
                root.is_bold = font.head.mac_style & 1 != 0;
                root.is_italic = font.head.mac_style & 2 != 0;
            }
        }
        root.family_name = font.family_name(d);
        root.style_name = font.style_name(d);
        root.postscript_name = font.ps_name(d);
        root.num_glyphs = font.num_glyphs;

        if is_scalable || has_outline {
            let head = font.head;
            root.bbox = BBox {
                x_min: i64::from(head.x_min),
                y_min: i64::from(head.y_min),
                x_max: i64::from(head.x_max),
                y_max: i64::from(head.y_max),
            };
            root.units_per_em = head.units_per_em;
            let hhea = font.hhea.unwrap_or_default();
            match font.os2 {
                // USE_TYPO_METRICS
                Some(os2) if os2.fs_selection & 128 != 0 => {
                    root.ascender = os2.typo_ascender;
                    root.descender = os2.typo_descender;
                    root.height = root.ascender.wrapping_sub(root.descender).wrapping_add(os2.typo_line_gap);
                }
                os2 => {
                    root.ascender = hhea.ascender;
                    root.descender = hhea.descender;
                    root.height = root.ascender.wrapping_sub(root.descender).wrapping_add(hhea.line_gap);
                    if root.ascender == 0
                        && root.descender == 0
                        && let Some(os2) = os2
                    {
                        if os2.typo_ascender != 0 || os2.typo_descender != 0 {
                            root.ascender = os2.typo_ascender;
                            root.descender = os2.typo_descender;
                            root.height = root.ascender.wrapping_sub(root.descender).wrapping_add(os2.typo_line_gap);
                        } else {
                            root.ascender = os2.win_ascent as i16;
                            root.descender = (os2.win_descent as i16).wrapping_neg();
                            root.height = root.ascender.wrapping_sub(root.descender);
                        }
                    }
                }
            }
            let post = font.post.unwrap_or_default();
            root.underline_position = post.underline_position.wrapping_sub(post.underline_thickness / 2);
            root.underline_thickness = post.underline_thickness;
        }

        if let Some((parsed, start, end)) = cff {
            // The CFF driver: glyphs are those of the CFF table; fonts that
            // are not CID-keyed have glyph names.
            root.num_glyphs = parsed.num_glyphs;
            if !parsed.is_cid() {
                root.has_glyph_names = true;
            }
            root.program = Program::Cff { font: Box::new(parsed), start, end };
        } else if let Some((parsed, start, end)) = cff2 {
            root.num_glyphs = parsed.num_glyphs;
            root.program = Program::Cff2 { font: Box::new(parsed), start, end };
        } else {
            // The TrueType driver.
            root.is_tricky = root.family_name.as_deref().is_some_and(is_tricky_family);
            if is_scalable || has_outline {
                // FreeType makes the character map from glyph names before it
                // reads `loca`, which may lower the number of glyphs: the
                // names must be read by now.
                if makes_charmap_from_names(&font) {
                    font.glyph_name(d, 0, font.maxp_glyphs);
                }
                // A `glyf` table without a `loca` table is not valid. A font
                // with neither may be of another kind to FreeType, but no
                // other driver takes it.
                let has_glyf = font.has_table(tag(b"glyf"));
                if font.load_loca(d).is_none() && (has_glyf || !font.has_table(tag(b"loca"))) {
                    return None;
                }
                root.num_glyphs = font.num_glyphs;
                // A font of bitmaps whose only outline is that of
                // `.notdef` is not scalable.
                if has_strikes && font.only_notdef_has_outline(d) {
                    root.is_scalable = false;
                }
            }
        }
        root.sfnt = Some(font);
        Some(root)
    }

    /// `cff_face_init` for a CFF font that is not in an sfnt with a `head`
    /// table.
    fn open_cff(d: &[u8], font: CffFont, start: usize, end: usize, in_sfnt: bool) -> Root {
        let top = &font.top;
        let is_cid = font.is_cid();
        let string = |sid: u16| font.sid_string(d, sid).map(<[u8]>::to_vec);

        let mut root = Root::new(Program::TrueType);
        root.num_faces = font.num_faces;
        root.num_glyphs = if is_cid { font.max_cid + 1 } else { font.num_glyphs };
        root.bbox = BBox {
            x_min: top.font_bbox[0] >> 16,
            y_min: top.font_bbox[1] >> 16,
            x_max: (top.font_bbox[2] + 0xFFFF) >> 16,
            y_max: (top.font_bbox[3] + 0xFFFF) >> 16,
        };
        root.units_per_em = font.units_per_em() as u16;
        root.ascender = root.bbox.y_max as i16;
        root.descender = root.bbox.y_min as i16;
        root.height = ((i32::from(root.units_per_em) * 12) / 10) as i16;
        if i32::from(root.height) < i32::from(root.ascender) - i32::from(root.descender) {
            root.height = (i32::from(root.ascender) - i32::from(root.descender)) as i16;
        }
        root.underline_position = (top.underline_position >> 16) as i16;
        root.underline_thickness = (top.underline_thickness >> 16) as i16;

        // The family and the style.
        let mut family_name = string(top.family_name);
        if family_name.is_none() {
            let mut name = c_str(&font.font_name).to_vec();
            remove_subset_prefix(&mut name);
            family_name = Some(name);
        }
        let mut style_name: Option<Vec<u8>> = None;
        if let (Some(family), Some(full)) = (family_name.as_mut(), string(top.full_name)) {
            // The style is what the full name has after the family name;
            // spaces and dashes are ignored in the comparison.
            let (mut fp, mut fam) = (0usize, 0usize);
            while fp < full.len() {
                let f = full[fp];
                let m = family.get(fam).copied().unwrap_or(0);
                if f == m {
                    fam += 1;
                    fp += 1;
                    continue;
                }
                if f == b' ' || f == b'-' {
                    fp += 1;
                    continue;
                }
                if m == b' ' || m == b'-' {
                    fam += 1;
                    continue;
                }
                if m == 0 {
                    let style = full[fp..].to_vec();
                    remove_style(family, &style);
                    style_name = Some(style);
                }
                break;
            }
        }
        root.family_name = family_name;
        root.style_name = Some(style_name.unwrap_or_else(|| b"Regular".to_vec()));
        root.postscript_name = Some(c_str(&font.font_name).to_vec());

        root.is_scalable = true;
        root.is_fixed_width = top.is_fixed_pitch;
        root.has_glyph_names = !is_cid;
        root.is_cid_keyed = is_cid && !in_sfnt;
        root.is_italic = top.italic_angle != 0;
        root.is_bold = string(top.weight).is_some_and(|w| w == b"Bold" || w == b"Black");
        if !root.is_bold
            && let Some(style) = &root.style_name
        {
            root.is_bold = style.starts_with(b"Bold") || style.starts_with(b"Black");
        }
        root.program = Program::Cff { font: Box::new(font), start, end };
        root
    }

    /// `T1_Face_Init`
    fn open_type1(font: Type1Font) -> Root {
        let mut root = Root::new(Program::TrueType);
        root.num_glyphs = font.num_glyphs();
        root.is_scalable = true;
        root.has_glyph_names = true;
        root.is_fixed_width = font.is_fixed_pitch;

        // The family and the style; some broken fonts only have a
        // `/FontName'.
        let family = font.family_name.as_deref().map(c_str);
        let mut style_name: Option<Vec<u8>> = None;
        if let Some(family) = family {
            if let Some(full) = font.full_name.as_deref().map(c_str) {
                let mut the_same = true;
                let (mut fp, mut fam) = (0usize, 0usize);
                while fp < full.len() {
                    let f = full[fp];
                    let m = family.get(fam).copied().unwrap_or(0);
                    if f == m {
                        fam += 1;
                        fp += 1;
                    } else if f == b' ' || f == b'-' {
                        fp += 1;
                    } else if m == b' ' || m == b'-' {
                        fam += 1;
                    } else {
                        the_same = false;
                        if m == 0 {
                            style_name = Some(full[fp..].to_vec());
                        }
                        break;
                    }
                }
                if the_same {
                    style_name = Some(b"Regular".to_vec());
                }
            }
            root.family_name = Some(family.to_vec());
        } else {
            root.family_name = font.font_name.as_deref().map(|n| c_str(n).to_vec());
        }
        let weight = font.weight.as_deref().map(c_str);
        root.style_name =
            Some(style_name.unwrap_or_else(|| weight.map_or_else(|| b"Regular".to_vec(), <[u8]>::to_vec)));
        root.postscript_name = font.font_name.as_deref().map(|n| c_str(n).to_vec());
        root.is_italic = font.italic_angle != 0;
        root.is_bold = weight.is_some_and(|w| w == b"Bold" || w == b"Black");

        root.bbox = BBox {
            x_min: font.font_bbox[0] >> 16,
            y_min: font.font_bbox[1] >> 16,
            x_max: (font.font_bbox[2] + 0xFFFF) >> 16,
            y_max: (font.font_bbox[3] + 0xFFFF) >> 16,
        };
        root.units_per_em = if font.units_per_em != 0 { font.units_per_em } else { 1000 };
        root.ascender = root.bbox.y_max as i16;
        root.descender = root.bbox.y_min as i16;
        root.height = ((i32::from(root.units_per_em) * 12) / 10) as i16;
        if i32::from(root.height) < i32::from(root.ascender) - i32::from(root.descender) {
            root.height = (i32::from(root.ascender) - i32::from(root.descender)) as i16;
        }
        root.underline_position = font.underline_position;
        root.underline_thickness = font.underline_thickness as i16;
        if let Some(blend) = &font.blend {
            root.weight_vector = blend.default_weight_vector.clone();
        }
        root.program = Program::Type1(Box::new(font));
        root
    }

    /// The character maps, in FreeType's order: those of `cmap`, a Unicode
    /// map made from glyph names where the font has no Unicode map, and the
    /// font's own encoding.
    fn build_charmaps(d: &[u8], root: &mut Root, unicode_from_name: UnicodeFromName) -> Vec<CharMapRec> {
        let mut charmaps: Vec<CharMapRec> = Vec::new();
        let unicode_rec = |map: UnicodeMap| CharMapRec {
            platform_id: PLATFORM_WINDOWS,
            encoding_id: WINDOWS_ENCODING_UNICODE,
            encoding: FontEncoding::Unicode,
            kind: CharMapKind::Unicode(Rc::new(map)),
        };

        if let Some(font) = &root.sfnt {
            for cmap in &font.charmaps {
                let encoding = sfnt_encoding(cmap.platform_id, cmap.encoding_id);
                charmaps.push(CharMapRec {
                    platform_id: cmap.platform_id,
                    encoding_id: cmap.encoding_id,
                    encoding,
                    kind: CharMapKind::Sfnt(*cmap),
                });
            }
            // A Unicode map from the names of the `post` table, if there is
            // none.
            if makes_charmap_from_names(font) {
                let maxp_glyphs = font.maxp_glyphs;
                if let Some(map) = UnicodeMap::new(
                    maxp_glyphs,
                    |g| font.glyph_name(d, g, maxp_glyphs).map(<[u8]>::to_vec),
                    unicode_from_name,
                ) {
                    charmaps.push(unicode_rec(map));
                }
            }
        }

        match &root.program {
            Program::Cff { font, start, end } => {
                let cff_data = d.get(*start..*end).unwrap_or(&[]);
                // An OpenType font that has a Unicode `cmap` uses it,
                // whatever the CFF part has.
                let skip_unicode = charmaps.iter().any(|c| {
                    (c.platform_id == PLATFORM_WINDOWS && c.encoding_id == WINDOWS_ENCODING_UNICODE)
                        || c.platform_id == PLATFORM_APPLE_UNICODE
                });
                // CID-keyed fonts have no glyph names to make a map from.
                let pure_cid = root.is_cid_keyed;
                if !skip_unicode
                    && !pure_cid
                    && let Some(map) = UnicodeMap::new(
                        font.num_glyphs,
                        |g| font.glyph_name(cff_data, g).map(<[u8]>::to_vec),
                        unicode_from_name,
                    )
                {
                    charmaps.push(unicode_rec(map));
                }
                if let Some(encoding) = &font.encoding
                    && encoding.count > 0
                    && !pure_cid
                {
                    let (encoding_id, name) = match encoding.offset {
                        0 => (ADOBE_ENCODING_STANDARD, FontEncoding::AdobeStandard),
                        1 => (ADOBE_ENCODING_EXPERT, FontEncoding::AdobeExpert),
                        _ => (ADOBE_ENCODING_CUSTOM, FontEncoding::AdobeCustom),
                    };
                    charmaps.push(CharMapRec {
                        platform_id: PLATFORM_ADOBE,
                        encoding_id,
                        encoding: name,
                        kind: CharMapKind::Table(Box::new(encoding.codes)),
                    });
                }
            }
            Program::Type1(font) => {
                let unicode = UnicodeMap::new(
                    font.num_glyphs(),
                    |g| font.glyph_names.get(g as usize).cloned(),
                    unicode_from_name,
                )
                .map(Rc::new);
                if let Some(map) = &unicode {
                    charmaps.push(CharMapRec {
                        platform_id: PLATFORM_WINDOWS,
                        encoding_id: WINDOWS_ENCODING_UNICODE,
                        encoding: FontEncoding::Unicode,
                        kind: CharMapKind::Unicode(Rc::clone(map)),
                    });
                }
                // The glyph of each code of a named encoding: the first
                // glyph with the name of the code.
                let by_name = |name_of: fn(u8) -> &'static str| {
                    let mut table = Box::new([0u16; 256]);
                    for code in 0..=255u8 {
                        let name = name_of(code).as_bytes();
                        if let Some(glyph) = font.glyph_names.iter().position(|g| c_str(g) == name) {
                            table[usize::from(code)] = glyph as u16;
                        }
                    }
                    CharMapKind::Table(table)
                };
                let rec = match font.encoding_type {
                    EncodingType::Standard => {
                        Some((ADOBE_ENCODING_STANDARD, FontEncoding::AdobeStandard, by_name(standard_encoding_name)))
                    }
                    EncodingType::Expert => {
                        Some((ADOBE_ENCODING_EXPERT, FontEncoding::AdobeExpert, by_name(expert_encoding_name)))
                    }
                    EncodingType::Array => Some((
                        ADOBE_ENCODING_CUSTOM,
                        FontEncoding::AdobeCustom,
                        CharMapKind::Custom {
                            count: font.encoding_code_last.saturating_sub(font.encoding_code_first),
                            indices: font.encoding_char_index.clone(),
                        },
                    )),
                    EncodingType::IsoLatin1 => {
                        unicode.map(|map| (ADOBE_ENCODING_LATIN1, FontEncoding::Latin1, CharMapKind::Unicode(map)))
                    }
                    EncodingType::None => None,
                };
                if let Some((encoding_id, encoding, kind)) = rec {
                    charmaps.push(CharMapRec { platform_id: PLATFORM_ADOBE, encoding_id, encoding, kind });
                }
            }
            Program::TrueType | Program::Cff2 { .. } => {}
        }
        charmaps
    }

    /// `find_unicode_charmap`: a map for all of Unicode before one for its
    /// first 65536 characters, the last of each kind first.
    fn find_unicode_charmap(&self) -> Option<usize> {
        let unicode = |c: &CharMapRec| c.encoding == FontEncoding::Unicode;
        self.charmaps
            .iter()
            .rposition(|c| {
                unicode(c)
                    && ((c.platform_id == PLATFORM_WINDOWS && c.encoding_id == WINDOWS_ENCODING_UCS4)
                        || (c.platform_id == PLATFORM_APPLE_UNICODE && c.encoding_id == 4))
            })
            .or_else(|| self.charmaps.iter().rposition(unicode))
    }

    fn cff_data(&self) -> &[u8] {
        match &self.program {
            Program::Cff { start, end, .. } | Program::Cff2 { start, end, .. } => {
                self.data.get(*start..*end).unwrap_or(&[])
            }
            _ => &[],
        }
    }

    // ---- What the font is ------------------------------------------------

    /// `GetData`: the font file.
    pub fn get_data(&self) -> &[u8] {
        &self.data
    }

    /// `GetNumFaces`: how many fonts the file has.
    pub fn get_num_faces(&self) -> i32 {
        self.num_faces as i32
    }

    /// What `GetFontFormat` asks FreeType: the kind of font.
    pub fn font_format(&self) -> FontFormat {
        match self.program {
            Program::TrueType => FontFormat::TrueType,
            Program::Cff { .. } | Program::Cff2 { .. } => FontFormat::Cff,
            Program::Type1(_) => FontFormat::Type1,
        }
    }

    /// `GetFontFormat`: "TrueType", "Type 1" or "CFF".
    pub fn get_font_format(&self) -> ByteString {
        ByteString::from(self.font_format().as_str())
    }

    /// `IsTtOt`: the font is in an sfnt container (`FT_FACE_FLAG_SFNT`).
    pub fn is_tt_ot(&self) -> bool {
        self.sfnt.is_some()
    }

    /// `IsScalable` (`FT_FACE_FLAG_SCALABLE`)
    pub fn is_scalable(&self) -> bool {
        self.is_scalable
    }

    /// `IsFixedWidth` (`FT_FACE_FLAG_FIXED_WIDTH`)
    pub fn is_fixed_width(&self) -> bool {
        self.is_fixed_width
    }

    /// `HasGlyphNames` (`FT_FACE_FLAG_GLYPH_NAMES`)
    pub fn has_glyph_names(&self) -> bool {
        self.has_glyph_names
    }

    /// `IsTricky` (`FT_FACE_FLAG_TRICKY`): a TrueType font that cannot be
    /// shown without its instructions. Known by family name only.
    pub fn is_tricky(&self) -> bool {
        self.is_tricky
    }

    /// `IsItalic` (`FT_STYLE_FLAG_ITALIC`)
    pub fn is_italic(&self) -> bool {
        self.is_italic
    }

    /// `IsBold` (`FT_STYLE_FLAG_BOLD`)
    pub fn is_bold(&self) -> bool {
        self.is_bold
    }

    /// `FT_FACE_FLAG_CID_KEYED`: a CID-keyed CFF font without an sfnt
    /// around it, whose glyph indices are CIDs.
    pub fn is_cid_keyed(&self) -> bool {
        self.is_cid_keyed
    }

    /// `FT_FACE_FLAG_MULTIPLE_MASTERS`: a multiple master Type 1 font or a
    /// variable OpenType font. Only the former can be varied here.
    pub fn has_multiple_masters(&self) -> bool {
        self.is_variable || matches!(&self.program, Program::Type1(font) if font.blend.is_some())
    }

    /// `GetFamilyName`: empty if the font has none.
    pub fn get_family_name(&self) -> ByteString {
        ByteString::from(self.family_name.clone().unwrap_or_default())
    }

    /// `GetStyleName`: empty if the font has none.
    pub fn get_style_name(&self) -> ByteString {
        ByteString::from(self.style_name.clone().unwrap_or_default())
    }

    /// `GetPostscriptName`: empty if the font has none.
    pub fn get_postscript_name(&self) -> ByteString {
        ByteString::from(self.postscript_name.clone().unwrap_or_default())
    }

    /// The family name, `None` where FreeType has a null pointer.
    pub fn family_name(&self) -> Option<&[u8]> {
        self.family_name.as_deref()
    }

    /// The style name, `None` where FreeType has a null pointer.
    pub fn style_name(&self) -> Option<&[u8]> {
        self.style_name.as_deref()
    }

    /// The PostScript name, `None` where FreeType has a null pointer.
    pub fn postscript_name(&self) -> Option<&[u8]> {
        self.postscript_name.as_deref()
    }

    /// `GetUnitsPerEm`
    pub fn get_units_per_em(&self) -> u16 {
        self.units_per_em
    }

    /// `EmAdjust`: font units to thousandths of an em, towards zero.
    pub fn em_adjust(&self, value: i32) -> i32 {
        if self.units_per_em == 0 {
            value
        } else {
            (i64::from(value) * 1000 / i64::from(self.units_per_em)) as i32
        }
    }

    /// `GetAscender`
    pub fn get_ascender(&self) -> i16 {
        self.ascender
    }

    /// `GetDescender`: negative below the baseline.
    pub fn get_descender(&self) -> i16 {
        self.descender
    }

    /// `FT_FaceRec::height`: the distance between two baselines.
    pub fn get_height(&self) -> i16 {
        self.height
    }

    /// `FT_FaceRec::underline_position`: the centre of the underline.
    pub fn get_underline_position(&self) -> i16 {
        self.underline_position
    }

    /// `FT_FaceRec::underline_thickness`
    pub fn get_underline_thickness(&self) -> i16 {
        self.underline_thickness
    }

    /// `GetBBox`: the bounding box of the font as PDFium keeps it:
    /// `left` is xMin, `top` is yMin, `right` is xMax, `bottom` is yMax.
    pub fn get_bbox(&self) -> Rect {
        Rect::new(
            saturate(self.bbox.x_min),
            saturate(self.bbox.y_min),
            saturate(self.bbox.x_max),
            saturate(self.bbox.y_max),
        )
    }

    /// `GetGlyphCount`
    pub fn get_glyph_count(&self) -> i32 {
        self.num_glyphs as i32
    }

    /// `FT_Get_Sfnt_Table(FT_SFNT_OS2)`: the `OS/2` table, if the font has
    /// a valid one.
    pub fn get_os2(&self) -> Option<Os2> {
        let os2 = self.sfnt.as_ref()?.os2?;
        Some(Os2 {
            version: os2.version,
            us_weight_class: os2.weight_class,
            fs_type: os2.fs_type,
            fs_selection: os2.fs_selection,
            panose: os2.panose,
            ul_unicode_range: os2.unicode_range,
            ul_code_page_range: os2.code_page_range,
        })
    }

    /// `GetOs2UnicodeRange`
    pub fn get_os2_unicode_range(&self) -> Option<[u32; 4]> {
        self.get_os2().map(|os2| os2.ul_unicode_range)
    }

    /// `GetOs2CodePageRange`
    pub fn get_os2_code_page_range(&self) -> Option<[u32; 2]> {
        self.get_os2().map(|os2| os2.ul_code_page_range)
    }

    /// `GetOs2Panose`: the family kind and the serif style.
    pub fn get_os2_panose(&self) -> Option<[u8; 2]> {
        self.get_os2().map(|os2| [os2.panose[0], os2.panose[1]])
    }

    /// `FT_Get_FSType_Flags`: the embedding licence bits, from the
    /// PostScript font itself before the `OS/2` table.
    pub fn get_fs_type_flags(&self) -> u16 {
        let from_program = match &self.program {
            Program::Type1(font) => font.fs_type.unwrap_or(0),
            Program::Cff { font, .. } => font
                .sid_string(self.cff_data(), font.top.embedded_postscript)
                .and_then(|ps| {
                    // The number of `/FSType N def`.
                    let start = ps.windows(7).position(|w| w == b"/FSType")? + 7;
                    let len = ps[start..].windows(3).position(|w| w == b"def")?;
                    let mut value = 0u16;
                    for &c in &ps[start..start + len] {
                        if c.is_ascii_digit() {
                            if value >= (u16::MAX - 9) / 10 {
                                return None;
                            }
                            value = value * 10 + u16::from(c - b'0');
                        } else if !matches!(c, b' ' | b'\n' | b'\r') {
                            return None;
                        }
                    }
                    Some(value)
                })
                .unwrap_or(0),
            _ => 0,
        };
        if from_program != 0 {
            return from_program;
        }
        self.get_os2().map_or(0, |os2| os2.fs_type)
    }

    /// `CanEmbed`: the licence does not forbid embedding.
    pub fn can_embed(&self) -> bool {
        // FT_FSTYPE_RESTRICTED_LICENSE_EMBEDDING and
        // FT_FSTYPE_BITMAP_EMBEDDING_ONLY.
        self.get_fs_type_flags() & (0x0002 | 0x0200) == 0
    }

    /// `GetSfntTable`: the bytes of a table of an sfnt font, by its tag;
    /// tag 0 gives the whole file. `None` for a font that is not an sfnt
    /// and for a table the font does not have.
    pub fn get_sfnt_table(&self, table: u32) -> Option<&[u8]> {
        let font = self.sfnt.as_ref()?;
        if table == 0 {
            return Some(&self.data);
        }
        font.table_data(&self.data, table)
    }

    // ---- Character maps --------------------------------------------------

    /// `GetCharMapCount`
    pub fn get_char_map_count(&self) -> usize {
        self.charmaps.len()
    }

    /// `GetCharMapPlatformIdByIndex`. Panics like PDFium if `index` is not
    /// below `get_char_map_count()`.
    pub fn get_char_map_platform_id_by_index(&self, index: usize) -> u16 {
        self.charmaps[index].platform_id
    }

    /// `GetCharMapEncodingIdByIndex`
    pub fn get_char_map_encoding_id_by_index(&self, index: usize) -> u16 {
        self.charmaps[index].encoding_id
    }

    /// `GetCharMapIdPairByIndex`
    pub fn get_char_map_id_pair_by_index(&self, index: usize) -> CharMapIdPair {
        CharMapIdPair { platform_id: self.charmaps[index].platform_id, encoding_id: self.charmaps[index].encoding_id }
    }

    /// `GetCharMapEncodingByIndex`: the encoding FreeType gives the map.
    pub fn get_char_map_encoding_by_index(&self, index: usize) -> FontEncoding {
        self.charmaps[index].encoding
    }

    /// `GetCurrentCharMap`: the index of the character map in force.
    pub fn get_current_char_map(&self) -> Option<usize> {
        self.charmap.get()
    }

    /// `GetCurrentCharMapEncoding`
    pub fn get_current_char_map_encoding(&self) -> Option<FontEncoding> {
        self.charmap.get().map(|i| self.charmaps[i].encoding)
    }

    /// `SetCharMap` (`FT_Set_Charmap`): makes a character map the one in
    /// force. `None`, an index the font does not have and a map of
    /// variation selectors (format 14) leave the map in force as it is;
    /// the result says whether it was set.
    pub fn set_char_map(&self, map: Option<usize>) -> bool {
        let Some(index) = map else {
            return false;
        };
        match self.charmaps.get(index) {
            Some(rec) if !matches!(&rec.kind, CharMapKind::Sfnt(c) if c.format == 14) => {
                self.charmap.set(Some(index));
                true
            }
            _ => false,
        }
    }

    /// `SetCharMapByIndex`
    pub fn set_char_map_by_index(&self, index: usize) {
        self.set_char_map(Some(index));
    }

    /// `SelectCharMap` (`FT_Select_Charmap`): the first map with this
    /// encoding; for Unicode the best one.
    pub fn select_char_map(&self, encoding: FontEncoding) -> bool {
        let found = if encoding == FontEncoding::Unicode {
            self.find_unicode_charmap()
        } else {
            self.charmaps.iter().position(|c| c.encoding == encoding)
        };
        if let Some(index) = found {
            self.charmap.set(Some(index));
        }
        found.is_some()
    }

    fn charmap_char_index(&self, rec: &CharMapRec, code: u32) -> u32 {
        match &rec.kind {
            CharMapKind::Sfnt(cmap) => cmap.char_index(&self.data, code, self.num_glyphs),
            CharMapKind::Unicode(map) => map.char_index(code),
            CharMapKind::Table(table) => table.get(code as usize).copied().map_or(0, u32::from),
            CharMapKind::Custom { count, indices } => {
                if code < *count {
                    indices.get(code as usize).copied().map_or(0, u32::from)
                } else {
                    0
                }
            }
        }
    }

    /// The next code after `code` with a glyph, and the glyph; glyph 0 at
    /// the end.
    fn charmap_char_next(&self, rec: &CharMapRec, code: u32) -> (u32, u32) {
        match &rec.kind {
            CharMapKind::Sfnt(cmap) => cmap.char_next(&self.data, code, self.num_glyphs).unwrap_or((0, 0)),
            CharMapKind::Unicode(map) => map.char_next(code),
            CharMapKind::Table(table) => {
                let mut code = code;
                while code < 255 {
                    code += 1;
                    let glyph = u32::from(table[code as usize]);
                    if glyph != 0 {
                        return (code, glyph);
                    }
                }
                (0, 0)
            }
            CharMapKind::Custom { count, indices } => {
                let mut code = code.saturating_add(1);
                while code < *count {
                    let glyph = indices.get(code as usize).copied().map_or(0, u32::from);
                    if glyph != 0 {
                        return (code, glyph);
                    }
                    code += 1;
                }
                (0, 0)
            }
        }
    }

    /// `GetCharIndex` (`FT_Get_Char_Index`): the glyph of a character code
    /// in the character map in force; 0 if there is none.
    pub fn get_char_index(&self, code: u32) -> u32 {
        let Some(index) = self.charmap.get() else {
            return 0;
        };
        let result = self.charmap_char_index(&self.charmaps[index], code);
        if result >= self.num_glyphs { 0 } else { result }
    }

    /// `FT_Get_Next_Char`: the next code after `code` that has a glyph in
    /// the character map in force, with its glyph; `(0, 0)` at the end.
    pub fn get_next_char(&self, code: u32) -> (u32, u32) {
        let Some(index) = self.charmap.get() else {
            return (0, 0);
        };
        if self.num_glyphs == 0 {
            return (0, 0);
        }
        let rec = &self.charmaps[index];
        let mut code = code;
        loop {
            let (next, glyph) = self.charmap_char_next(rec, code);
            if glyph == 0 {
                return (0, 0);
            }
            if glyph < self.num_glyphs {
                return (next, glyph);
            }
            // A glyph the font does not have: go on. A map that does not
            // move forward ends the search.
            if next <= code {
                return (0, 0);
            }
            code = next;
        }
    }

    /// `FT_Get_First_Char`: the first code that has a glyph in the
    /// character map in force, with its glyph; `(0, 0)` if there is none.
    pub fn get_first_char(&self) -> (u32, u32) {
        if self.charmap.get().is_none() || self.num_glyphs == 0 {
            return (0, 0);
        }
        let glyph = self.get_char_index(0);
        if glyph != 0 { (0, glyph) } else { self.get_next_char(0) }
    }

    /// `GetCharCodesAndIndices`: the codes up to `max_char` of the
    /// character map in force, with their glyphs, in order.
    pub fn get_char_codes_and_indices(&self, max_char: u32) -> Vec<CharCodeAndIndex> {
        let (char_code, glyph_index) = self.get_first_char();
        if char_code > max_char {
            return Vec::new();
        }
        let mut results = vec![CharCodeAndIndex { char_code, glyph_index }];
        let mut last = char_code;
        loop {
            let (char_code, glyph_index) = self.get_next_char(last);
            if char_code > max_char || glyph_index == 0 {
                return results;
            }
            results.push(CharCodeAndIndex { char_code, glyph_index });
            last = char_code;
        }
    }

    // ---- Glyph names -----------------------------------------------------

    /// `FT_Get_Glyph_Name`: the name of a glyph; `None` where FreeType
    /// reports an error (a glyph the font does not have).
    pub fn glyph_name(&self, glyph_index: u32) -> Option<&[u8]> {
        if glyph_index >= self.num_glyphs {
            return None;
        }
        let post_name = |font: &Sfnt| font.glyph_name(&self.data, glyph_index, font.num_glyphs);
        match &self.program {
            Program::TrueType | Program::Cff2 { .. } => post_name(self.sfnt.as_ref()?),
            Program::Cff { font, .. } => Some(font.glyph_name(self.cff_data(), glyph_index).unwrap_or(&[])),
            Program::Type1(font) => font.glyph_names.get(glyph_index as usize).map(|n| c_str(n)),
        }
    }

    /// `GetGlyphName`: the name of a glyph, cut to 255 bytes; empty if it
    /// has none.
    pub fn get_glyph_name(&self, glyph_index: u32) -> ByteString {
        let name = self.glyph_name(glyph_index).unwrap_or(&[]);
        ByteString::from(&name[..name.len().min(255)])
    }

    /// `GetNameIndex` (`FT_Get_Name_Index`): the first glyph with this
    /// name; 0 if there is none or the font has no glyph names.
    pub fn get_name_index(&self, name: &[u8]) -> u32 {
        if !self.has_glyph_names {
            return 0;
        }
        let indices = self.name_indices.get_or_init(|| {
            let mut map: HashMap<Vec<u8>, u32> = HashMap::new();
            let count = match &self.program {
                Program::Cff { font, .. } => font.num_glyphs.min(self.num_glyphs),
                _ => self.num_glyphs,
            };
            for glyph in 0..count {
                if let Some(glyph_name) = self.glyph_name(glyph) {
                    map.entry(glyph_name.to_vec()).or_insert(glyph);
                }
            }
            map
        });
        indices.get(c_str(name)).copied().unwrap_or(0)
    }

    // ---- Glyphs ----------------------------------------------------------

    /// The outline of a glyph and its advance, in font units.
    fn load_unscaled(&self, glyph_index: u32) -> Option<(Outline, i64)> {
        if glyph_index >= self.num_glyphs {
            return None;
        }
        match &self.program {
            Program::TrueType => {
                let glyph = self.sfnt.as_ref()?.load_glyph(&self.data, glyph_index, None)?;
                Some((glyph.outline, glyph.advance))
            }
            Program::Cff { .. } | Program::Cff2 { .. } => self.load_cff(glyph_index, None, false),
            Program::Type1(font) => {
                let result = font.load_glyph(glyph_index, &self.weight_vector.borrow())?;
                Some((result.outline, i64::from(result.advance_x)))
            }
        }
    }

    /// The outline and the advance of a glyph of a CFF or CFF2 font: in font
    /// units, or in 26.6 pixels for a size, where they can be hinted.
    fn load_cff(&self, glyph_index: u32, size: Option<&SizeMetrics>, hinted: bool) -> Option<(Outline, i64)> {
        if glyph_index >= self.num_glyphs {
            return None;
        }
        let scale = size.map(|size| (size.x_scale, size.y_scale));
        let hinted_upem = hinted.then_some(u32::from(self.units_per_em));
        match &self.program {
            Program::Cff { font, .. } => {
                let mut charstring_index = glyph_index;
                if font.has_cid_map() {
                    // The glyph index is a CID; CID 0 is glyph 0.
                    if glyph_index != 0 {
                        charstring_index = font.cid_to_gindex(glyph_index).filter(|&g| g != 0)?;
                    }
                } else if glyph_index >= font.num_glyphs {
                    return None;
                }
                // An OpenType font takes the advance from `hmtx`.
                let hmtx_advance = self
                    .sfnt
                    .as_ref()
                    .filter(|s| s.hhea.is_some_and(|h| h.number_of_h_metrics != 0))
                    .map(|s| i64::from(s.h_metrics(&self.data, glyph_index).0));
                let result = font.load_glyph(self.cff_data(), charstring_index, hmtx_advance, scale, hinted_upem)?;
                Some((result.outline, i64::from(result.advance_x)))
            }
            Program::Cff2 { font, .. } => {
                // The font as it is designed; the advance is in `hmtx`.
                let result = font.load_glyph(self.cff_data(), glyph_index, scale, hinted_upem)?;
                let advance = self.sfnt.as_ref().map_or(0, |s| i64::from(s.h_metrics(&self.data, glyph_index).0));
                Some((result.outline, scale.map_or(advance, |(x_scale, _)| mul_fix(advance, x_scale))))
            }
            _ => None,
        }
    }

    fn make_glyph(outline: Outline, advance: i64) -> Glyph {
        let cbox = outline.get_cbox();
        Glyph {
            metrics: GlyphMetrics {
                width: cbox.x_max - cbox.x_min,
                height: cbox.y_max - cbox.y_min,
                hori_bearing_x: cbox.x_min,
                hori_bearing_y: cbox.y_max,
                hori_advance: advance,
            },
            outline,
            has_overlaps: false,
            drop_out_modes: Vec::new(),
        }
    }

    /// `LoadGlyph(glyph_index, /*scale=*/false)`: what
    /// `FT_Load_Glyph(FT_LOAD_NO_SCALE)` leaves in the glyph slot, in font
    /// units: the outline, its bounding box and the advance width. `None`
    /// where FreeType reports an error.
    pub fn load_glyph(&self, glyph_index: u32) -> Option<Glyph> {
        let (outline, advance) = self.load_unscaled(glyph_index)?;
        Some(Self::make_glyph(outline, advance))
    }

    /// `FT_Set_Pixel_Sizes`: a size of 0 means the other one.
    fn size_metrics(&self, pixel_width: u32, pixel_height: u32) -> Option<SizeMetrics> {
        if self.units_per_em == 0 {
            return None;
        }
        let width = if pixel_width == 0 { pixel_height } else { pixel_width }.clamp(1, 0xFFFF);
        let height = if pixel_height == 0 { pixel_width } else { pixel_height }.clamp(1, 0xFFFF);
        Some(SizeMetrics {
            x_ppem: i64::from(width),
            y_ppem: i64::from(height),
            x_scale: div_fix(i64::from(width) * 64, i64::from(self.units_per_em)),
            y_scale: div_fix(i64::from(height) * 64, i64::from(self.units_per_em)),
        })
    }

    /// `FT_Load_Glyph(FT_LOAD_NO_HINTING | FT_LOAD_NO_BITMAP)` after
    /// `FT_Set_Pixel_Sizes(pixel_width, pixel_height)` and
    /// `FT_Set_Transform(matrix)`: the glyph in 26.6 pixels, not fitted to
    /// the pixel grid. A size of 0 means the other one. The metrics are
    /// those before the transformation, as in FreeType.
    ///
    /// FreeType would still hint the glyphs of a tricky font
    /// ([`Face::is_tricky`]); for that there is [`Face::load_glyph_hinted`].
    pub fn load_glyph_scaled(
        &self,
        glyph_index: u32,
        pixel_width: u32,
        pixel_height: u32,
        matrix: Option<&FixedMatrix>,
    ) -> Option<Glyph> {
        let metrics = self.size_metrics(pixel_width, pixel_height)?;
        let SizeMetrics { x_scale, y_scale, .. } = metrics;
        let mut glyph = match &self.program {
            Program::TrueType => {
                if glyph_index >= self.num_glyphs {
                    return None;
                }
                let loaded = self.sfnt.as_ref()?.load_glyph(&self.data, glyph_index, Some((x_scale, y_scale)))?;
                Self::make_loaded_glyph(loaded)
            }
            Program::Cff { .. } | Program::Cff2 { .. } => {
                let (outline, advance) = self.load_cff(glyph_index, Some(&metrics), false)?;
                Self::make_glyph(outline, advance)
            }
            Program::Type1(_) => {
                let (mut outline, advance) = self.load_unscaled(glyph_index)?;
                outline.scale(x_scale, y_scale);
                Self::make_glyph(outline, mul_fix(advance, x_scale))
            }
        };
        if let Some(matrix) = matrix
            && !matrix.is_identity()
        {
            glyph.outline.transform(matrix);
        }
        glyph.outline.contours.shrink_to_fit();
        Some(glyph)
    }

    fn make_loaded_glyph(loaded: LoadedGlyph) -> Glyph {
        Glyph {
            has_overlaps: loaded.overlap,
            drop_out_modes: loaded.drop_out_modes,
            ..Self::make_glyph(loaded.outline, loaded.advance)
        }
    }

    /// `FT_Load_Glyph(FT_LOAD_NO_BITMAP)`: like [`Face::load_glyph_scaled`],
    /// but the instructions of a TrueType font first fit the glyph to the
    /// pixel grid, as version 40 of FreeType's interpreter runs them for
    /// gray pixels, and the hints of a CFF font its stems. `matrix` comes
    /// after that. The metrics are in whole pixels.
    ///
    /// With `pedantic` (`FT_LOAD_PEDANTIC`) mistakes of the instructions
    /// make the load fail, otherwise most of them are passed over. As in
    /// FreeType, what the first hinted glyph is loaded with counts for all
    /// glyphs of the face, and nothing fails in a font without a font
    /// program (`fpgm`). The hints of CFF fonts have no such mistakes.
    /// Type 1 fonts are not hinted here; FreeType also does that, but
    /// PDFium does not ask for it in fonts that are not in an sfnt. It loads
    /// a glyph again without hinting where this gives `None`.
    pub fn load_glyph_hinted(
        &self,
        glyph_index: u32,
        pixel_width: u32,
        pixel_height: u32,
        matrix: Option<&FixedMatrix>,
        pedantic: bool,
    ) -> Option<Glyph> {
        let metrics = self.size_metrics(pixel_width, pixel_height)?;
        if glyph_index >= self.num_glyphs {
            return None;
        }
        let mut glyph = match &self.program {
            Program::TrueType => self.load_tt_hinted(glyph_index, metrics, pedantic)?,
            Program::Cff { .. } | Program::Cff2 { .. } => {
                let (outline, advance) = self.load_cff(glyph_index, Some(&metrics), true)?;
                Self::make_glyph(outline, advance)
            }
            Program::Type1(_) => return self.load_glyph_scaled(glyph_index, pixel_width, pixel_height, matrix),
        };
        glyph.metrics.fit_to_grid();
        if let Some(matrix) = matrix
            && !matrix.is_identity()
        {
            glyph.outline.transform(matrix);
        }
        Some(glyph)
    }

    fn load_tt_hinted(&self, glyph_index: u32, metrics: SizeMetrics, pedantic: bool) -> Option<Glyph> {
        let mut hinter = self.hinter.borrow_mut();
        let hinter = hinter.get_or_insert_with(|| Hinter::new(metrics));
        if hinter.metrics() != metrics {
            hinter.set_metrics(metrics);
        }
        let sfnt = self.sfnt.as_ref()?;
        let loaded = sfnt.load_glyph_hinted(&self.data, glyph_index, hinter, self.is_tricky, pedantic)?;
        Some(Self::make_loaded_glyph(loaded))
    }

    /// The first half of `LoadGlyphPath`: the outline PDFium walks to make
    /// a path, in 26.6 units of a 64 pixel em (so a point is its value
    /// divided by 4096 in ems).
    ///
    /// `skew` is `GetSkewFromAngle` of the substitute font's italic angle
    /// (0 for none), applied to x, or to y if `is_vertical`.
    /// `embolden_level` is `GetEmboldenLevelForLoad()` (applied if
    /// positive). For the built-in generic fonts call
    /// [`Face::adjust_variation_params`] first.
    pub fn load_glyph_outline(
        &self,
        glyph_index: u32,
        skew: i32,
        is_vertical: bool,
        embolden_level: i64,
    ) -> Option<Outline> {
        let mut matrix = FixedMatrix::IDENTITY;
        if skew != 0 {
            if is_vertical {
                matrix.yx += matrix.yy * i64::from(skew) / 100;
            } else {
                matrix.xy -= matrix.xx * i64::from(skew) / 100;
            }
        }
        let mut glyph = if self.is_tricky {
            self.load_glyph_hinted(glyph_index, 0, 64, Some(&matrix), false)?
        } else {
            self.load_glyph_scaled(glyph_index, 0, 64, Some(&matrix))?
        };
        if embolden_level > 0 {
            // An outline FreeType cannot embolden is left as it is.
            let _ = glyph.outline.embolden(embolden_level);
        }
        Some(glyph.outline)
    }

    /// `GetGlyphTTWidth`: the advance of a loaded glyph in thousandths of
    /// an em, rounded.
    pub fn get_glyph_tt_width(&self, glyph: &Glyph) -> i32 {
        normalize_font_metric(glyph.metrics.hori_advance, self.units_per_em)
    }

    /// `GetGlyphWidth`: the advance of a glyph in thousandths of an em,
    /// towards zero; 0 if the glyph cannot be loaded. For PDFium's built-in
    /// generic fonts (`built_in_generic_font`), the design is first set for
    /// `dest_width` and `weight` with [`Face::adjust_variation_params`].
    pub fn get_glyph_width(&self, glyph_index: u32, dest_width: i32, weight: i32, built_in_generic_font: bool) -> i32 {
        if built_in_generic_font {
            self.adjust_variation_params(glyph_index, dest_width, weight);
        }
        let Some((_, horizontal_advance)) = self.load_unscaled(glyph_index) else {
            return 0;
        };
        if !(THOUSANDTH_MIN_INT..=THOUSANDTH_MAX_INT).contains(&horizontal_advance) {
            return 0;
        }
        self.em_adjust(horizontal_advance as i32)
    }

    /// `GetGlyphBBox`: the bounding box of a loaded glyph in thousandths of
    /// an em, with the top above the bottom: `top` is yMax, `bottom` is
    /// yMin.
    pub fn get_glyph_bbox(&self, glyph: &Glyph) -> Rect {
        let left = glyph.metrics.hori_bearing_x;
        let top = glyph.metrics.hori_bearing_y;
        let upem = self.units_per_em;
        Rect::new(
            normalize_font_metric(left, upem),
            normalize_font_metric(top, upem),
            normalize_font_metric(left.saturating_add(glyph.metrics.width), upem),
            normalize_font_metric(top.saturating_sub(glyph.metrics.height), upem),
        )
    }

    /// The bounding box in whole pixels of a hinted glyph at a pixel size,
    /// which PDFium asks for in a tricky font.
    fn pixel_cbox(&self, glyph_index: u32, ppem: u32) -> Option<BBox> {
        let glyph = self.load_glyph_hinted(glyph_index, ppem, ppem, None, false)?;
        let cbox = glyph.outline.get_cbox();
        Some(BBox {
            x_min: cbox.x_min >> 6,
            y_min: cbox.y_min >> 6,
            x_max: (cbox.x_max + 63) >> 6,
            y_max: (cbox.y_max + 63) >> 6,
        })
    }

    /// `GetFontGlyphBBox`: the bounding box of a glyph in thousandths of an
    /// em, towards zero, with `top` below `bottom`: `top` is yMin, `bottom`
    /// is yMax. `None` if the glyph cannot be loaded.
    pub fn get_font_glyph_bbox(&self, glyph_index: u32) -> Option<Rect> {
        if self.is_tricky {
            let cbox = self.pixel_cbox(glyph_index, 1000)?;
            let mut result = scaled_rect(cbox.x_min, cbox.y_max, cbox.x_max, cbox.y_min, 1000, 1000);
            result.top = result.top.min(i32::from(self.ascender));
            result.bottom = result.bottom.max(i32::from(self.descender));
            return Some(result);
        }
        let glyph = self.load_glyph(glyph_index)?;
        let m = glyph.metrics;
        let em = i64::from(self.units_per_em);
        Some(scaled_rect(
            m.hori_bearing_x,
            m.hori_bearing_y - m.height,
            m.hori_bearing_x + m.width,
            m.hori_bearing_y,
            em,
            em,
        ))
    }

    /// `GetCharBBox`: the bounding box of a glyph in thousandths of an em
    /// with a 64th added to the top; all zero if the glyph cannot be
    /// loaded. `top` is yMax, `bottom` is yMin.
    pub fn get_char_bbox(&self, glyph_index: u32) -> Rect {
        let mut rect = Rect::default();
        if self.is_tricky {
            if let Some(cbox) = self.pixel_cbox(glyph_index, 64) {
                let c = |v: i64| v.clamp(-2147483, 2147483) * 1000 / 64;
                rect = Rect::new(c(cbox.x_min) as i32, c(cbox.y_max) as i32, c(cbox.x_max) as i32, c(cbox.y_min) as i32);
                rect.top = rect.top.min(i32::from(self.ascender));
                rect.bottom = rect.bottom.max(i32::from(self.descender));
            }
        } else if let Some(glyph) = self.load_glyph(glyph_index) {
            rect = self.get_glyph_bbox(&glyph);
            if rect.top <= MAX_RECT_TOP {
                rect.top += rect.top / 64;
            } else {
                rect.top = i32::MAX;
            }
        }
        rect
    }

    // ---- Multiple masters ------------------------------------------------

    /// `FT_Get_MM_Var` for a multiple master Type 1 font: its axes, with
    /// the least, the default and the greatest design coordinate of each.
    pub fn get_mm_var(&self) -> Option<MmVar> {
        let Program::Type1(font) = &self.program else {
            return None;
        };
        let blend = font.blend.as_ref()?;
        let mut axis = Vec::with_capacity(blend.num_axis);
        for i in 0..blend.num_axis {
            let (minimum, maximum) = blend.axis_range(i)?;
            axis.push(MmAxis {
                name: ByteString::from(blend.axis_names.get(i).cloned().unwrap_or_default()),
                minimum: minimum << 16,
                def: blend.axis_default(i)?,
                maximum: maximum << 16,
            });
        }
        Some(MmVar { num_designs: blend.num_designs as u32, axis })
    }

    /// `FT_Set_MM_Design_Coordinates`: chooses the design of a multiple
    /// master font; one coordinate for each axis, in the units of the
    /// axis (not 16.16). Coordinates beyond an axis count as its end.
    /// False if the font is not a multiple master font.
    pub fn set_mm_design_coordinates(&self, coords: &[i64]) -> bool {
        let Program::Type1(font) = &self.program else {
            return false;
        };
        let Some(blend) = &font.blend else {
            return false;
        };
        *self.weight_vector.borrow_mut() = blend.design_to_weight_vector(coords);
        true
    }

    /// The weight vector in force of a multiple master font: how much of
    /// each master design goes into a glyph, 16.16.
    pub fn get_mm_weight_vector(&self) -> Vec<i32> {
        self.weight_vector.borrow().clone()
    }

    /// The font bounding box of the design in force of a multiple master
    /// font, rounded outwards. FreeType does not compute it: its bounding
    /// box, and so [`Face::get_bbox`], is that of the first master design.
    pub fn get_mm_bbox(&self) -> Option<Rect> {
        let Program::Type1(font) = &self.program else {
            return None;
        };
        let b = font.blend.as_ref()?.blended_bbox(&self.weight_vector.borrow())?;
        Some(Rect::new(saturate(b[0] >> 16), saturate(b[1] >> 16), saturate((b[2] + 0xFFFF) >> 16), saturate((b[3] + 0xFFFF) >> 16)))
    }

    /// The values of an entry of the Private dictionary (`BlueValues`,
    /// `StdHW`, `StdVW`, `StemSnapH`, `BlueScale`, `ForceBold` and so on) in
    /// the design in force of a multiple master font, as 16.16 numbers.
    pub fn get_mm_private(&self, key: &[u8]) -> Option<Vec<i64>> {
        let Program::Type1(font) = &self.program else {
            return None;
        };
        font.blend.as_ref()?.blended_private(key, &self.weight_vector.borrow())
    }

    /// `AdjustVariationParams`: sets the design of one of PDFium's two
    /// generic multiple master fonts so that the font has the given
    /// `weight` (0 for the font's own) and the glyph is `dest_width`
    /// thousandths of an em wide (0 for the font's own width axis).
    pub fn adjust_variation_params(&self, glyph_index: u32, dest_width: i32, weight: i32) {
        let Some(variation_desc) = self.get_mm_var() else {
            return;
        };
        let axis = |i: usize| variation_desc.axis.get(i);
        let mut coords = [0i64; 2];
        coords[0] = if weight == 0 { axis(0).map_or(0, |a| a.def / 65536) } else { i64::from(weight) };

        if dest_width == 0 {
            coords[1] = axis(1).map_or(0, |a| a.def / 65536);
        } else {
            let min_param = axis(1).map_or(0, |a| a.minimum / 65536);
            let max_param = axis(1).map_or(0, |a| a.maximum / 65536);
            let upem = i64::from(self.units_per_em.max(1));
            let mut width_at = |param: i64| {
                coords[1] = param;
                self.set_mm_design_coordinates(&coords);
                self.load_unscaled(glyph_index).map_or(0, |(_, advance)| advance.saturating_mul(1000) / upem)
            };
            let min_width = width_at(min_param);
            let max_width = width_at(max_param);
            if max_width == min_width {
                return;
            }
            coords[1] = min_param
                + (max_param - min_param).saturating_mul(i64::from(dest_width) - min_width) / (max_width - min_width);
        }
        self.set_mm_design_coordinates(&coords);
    }
}
