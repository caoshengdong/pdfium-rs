// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/font/cpdf_font.cpp, cpdf_font.h

//! The fonts of a PDF file.
//!
//! [`Font`] stands for `CPDF_Font` and its subclasses. It is made from a
//! font dictionary by [`Font::create`], is shared as an `Rc<Font>`, and does
//! not change afterwards as far as its users can see: all methods take
//! `&self`, and what PDFium works out when it is first asked for is kept in
//! cells.

use std::any::Any;
use std::cell::{Cell, OnceCell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};

use fxcrt::codepage::{Charset, CodePage};
use fxcrt::{ByteString, Matrix, PointF, Rect};
use fxge::dib::dibitmap::DIBitmap;
use fxge::font_standard::StandardFont;
use fxge::font_util::{
    FONT_STYLE_ITALIC, FONT_STYLE_NON_SYMBOLIC, FONT_USE_EXTERN_ATTR, FONT_WEIGHT_NORMAL,
    normalize_font_metric,
};
use fxge::{Face, FontMgr, TextCharPos};
use parser::{Dictionary, Document, Stream, StreamAcc};

use crate::cid_font::CidFont;
use crate::font_encoding::{FontEncoding, char_name_from_predefined_char_set};
use crate::to_unicode_map::ToUnicodeMap;
use crate::true_type_font::TrueTypeFont;
use crate::type1_font::Type1Font;
use crate::type3_char::Type3Char;
use crate::type3_font::Type3Font;

/// `kChineseFontNames`: the first four bytes of the names, in GBK, of
/// SimSun, KaiTi, SimHei, FangSong and NSimSun.
const CHINESE_FONT_NAMES: [[u8; 4]; 5] = [
    [0xCB, 0xCE, 0xCC, 0xE5],
    [0xBF, 0xAC, 0xCC, 0xE5],
    [0xBA, 0xDA, 0xCC, 0xE5],
    [0xB7, 0xC2, 0xCB, 0xCE],
    [0xD0, 0xC2, 0xCB, 0xCE],
];

/// `CPDF_Font::FormIface`: the content of a glyph of a Type 3 font.
/// Implemented by the form objects of the page layer, which is above this
/// crate.
///
/// Whoever draws the glyph gets the implementing type back from
/// [`Type3Char::form`] by upcasting:
///
/// ```ignore
/// let form: Rc<dyn FormIface> = type3_char.form().unwrap();
/// let form = (form as Rc<dyn Any>).downcast::<Form>().unwrap();
/// ```
pub trait FormIface: Any {
    /// `ParseContentForType3Char`: runs the character procedure. Its `d0` or
    /// `d1` operator is to call [`Type3Char::initialize_from_stream_data`]
    /// on `type3_char`, which the parser may keep a handle of while it runs.
    fn parse_content_for_type3_char(&mut self, type3_char: &Rc<Type3Char>);

    /// `HasPageObjects`: whether the procedure draws anything. If not, the
    /// form is dropped after it was measured.
    fn has_page_objects(&self) -> bool;

    /// `CalcBoundingBox`, in the units of the character procedure.
    fn calc_bounding_box(&self) -> fxcrt::FloatRect;

    /// `GetBitmapAndMatrixFromSoleImageOfForm`: the image, if the form is
    /// one image and nothing else.
    fn get_bitmap_and_matrix_from_sole_image_of_form(&self) -> Option<(Rc<DIBitmap>, Matrix)>;
}

/// `CPDF_Font::FormFactoryIface`: makes the form of a character procedure.
///
/// A Type 3 font holds on to the factory. In PDFium it is the page data of
/// the document; as that also holds the fonts, implement this for a type of
/// its own that does not (all that is needed is in the arguments).
pub trait FormFactoryIface {
    /// `CreateForm`: a form that is not parsed yet. `page_resources` is the
    /// `/Resources` of the font or, if it has none, those given to
    /// [`Type3Font::set_page_resources`].
    fn create_form(
        &self,
        document: &Rc<Document>,
        page_resources: Option<Rc<Dictionary>>,
        form_stream: Rc<Stream>,
    ) -> Box<dyn FormIface>;
}

/// What `CPDF_Font` has for all its subclasses.
pub(crate) struct FontBase {
    /// `document_`
    pub(crate) document: Weak<Document>,
    pub(crate) font_mgr: Rc<FontMgr>,
    /// `resource_name_`: the resource name for this font.
    resource_name: RefCell<ByteString>,
    /// `font_`
    pub(crate) font: fxge::Font,
    /// `font_fallbacks_`: there is never more than one.
    font_fallback: OnceCell<fxge::Font>,
    /// `font_file_`: is there if the font program in the file is used.
    pub(crate) font_file: Option<Rc<StreamAcc>>,
    pub(crate) font_dict: Rc<Dictionary>,
    pub(crate) base_font_name: ByteString,
    /// `to_unicode_map_` and `to_unicode_loaded_`
    to_unicode_map: OnceCell<Option<ToUnicodeMap>>,
    pub(crate) flags: u32,
    pub(crate) stem_v: i32,
    font_weight: Option<i32>,
    pub(crate) ascent: Cell<i32>,
    pub(crate) descent: Cell<i32>,
    pub(crate) italic_angle: i32,
    pub(crate) font_bbox: Cell<Rect>,
}

impl FontBase {
    /// `CPDF_Font(CPDF_Document*, RetainPtr<CPDF_Dictionary>)`
    pub(crate) fn new(
        document: Weak<Document>,
        font_dict: Rc<Dictionary>,
        font_mgr: Rc<FontMgr>,
    ) -> Self {
        FontBase {
            document,
            font_mgr,
            resource_name: RefCell::default(),
            font: fxge::Font::new(),
            font_fallback: OnceCell::new(),
            font_file: None,
            base_font_name: font_dict.get_byte_string_for("BaseFont"),
            font_dict,
            to_unicode_map: OnceCell::new(),
            flags: 0,
            stem_v: 0,
            font_weight: None,
            ascent: Cell::new(0),
            descent: Cell::new(0),
            italic_angle: 0,
            font_bbox: Cell::default(),
        }
    }

    /// `CPDF_Font::LoadUnicodeMap`
    fn to_unicode_map(&self) -> Option<&ToUnicodeMap> {
        self.to_unicode_map
            .get_or_init(|| {
                self.font_dict
                    .get_stream_for("ToUnicode")
                    .map(ToUnicodeMap::new)
            })
            .as_ref()
    }

    /// `CPDF_Font::UnicodeFromCharCode`
    pub(crate) fn unicode_from_char_code(&self, charcode: u32) -> Vec<u32> {
        self.to_unicode_map()
            .map_or(Vec::new(), |map| map.lookup_wide(charcode))
    }

    /// `CPDF_Font::CharCodeFromUnicode`
    pub(crate) fn char_code_from_unicode(&self, unicode: u32) -> Option<u32> {
        self.to_unicode_map()?.reverse_lookup(unicode)
    }

    /// `CPDF_Document::GetFontFileStreamAcc`. A document that is only read
    /// with the parser has no page data to keep font files; then the font
    /// has it for itself.
    fn get_font_file_stream_acc(&self, font_file: Rc<Stream>) -> Option<Rc<StreamAcc>> {
        if let Some(document) = self.document.upgrade()
            && document.get_page_data().is_some()
        {
            return document.get_font_file_stream_acc(font_file);
        }
        let mut stream_acc = StreamAcc::new(font_file);
        stream_acc.load_all_data_filtered();
        Some(Rc::new(stream_acc))
    }

    /// `CPDF_Document::MaybePurgeFontFileStreamAcc`, for the font file.
    fn purge_font_file(&mut self) {
        if let Some(font_file) = self.font_file.take()
            && let Some(document) = self.document.upgrade()
        {
            document.maybe_purge_font_file_stream_acc(font_file);
        }
    }

    /// `CPDF_Font::LoadFontDescriptor`. `is_vert_writing` is what
    /// `IsVertWriting` gives at this time.
    pub(crate) fn load_font_descriptor(&mut self, font_desc: &Dictionary, is_vert_writing: bool) {
        self.flags = font_desc.get_integer_for_or("Flags", FONT_STYLE_NON_SYMBOLIC as i32) as u32;
        let italic_angle = font_desc.get_integer_for("ItalicAngle");
        let exist_italic_angle = font_desc.key_exist("ItalicAngle");
        if italic_angle < 0 {
            self.flags |= FONT_STYLE_ITALIC;
            self.italic_angle = italic_angle;
        }
        let exist_stem_v = font_desc.key_exist("StemV");
        if exist_stem_v {
            self.stem_v = font_desc.get_integer_for("StemV");
        }
        let font_weight = font_desc.get_integer_for("FontWeight");
        let has_valid_font_weight = font_weight > 0;
        if has_valid_font_weight {
            self.font_weight = Some(font_weight);
        }
        let exist_ascent = font_desc.key_exist("Ascent");
        if exist_ascent {
            self.ascent.set(font_desc.get_integer_for("Ascent"));
        }
        let exist_descent = font_desc.key_exist("Descent");
        if exist_descent {
            self.descent.set(font_desc.get_integer_for("Descent"));
        }
        let exist_cap_height = font_desc.key_exist("CapHeight");
        if exist_italic_angle
            && exist_ascent
            && exist_cap_height
            && exist_descent
            && (exist_stem_v || has_valid_font_weight)
        {
            self.flags |= FONT_USE_EXTERN_ATTR;
        }
        if self.descent.get() > 10 {
            self.descent.set(-self.descent.get());
        }
        if let Some(bbox) = font_desc.get_array_for("FontBBox") {
            self.font_bbox.set(Rect {
                left: bbox.get_integer_at(0),
                bottom: bbox.get_integer_at(1),
                right: bbox.get_integer_at(2),
                top: bbox.get_integer_at(3),
            });
        }

        let Some(font_file) = ["FontFile", "FontFile2", "FontFile3"]
            .into_iter()
            .find_map(|key| font_desc.get_stream_for(key))
        else {
            return;
        };

        let key = font_file.key_for_cache();
        self.font_file = self.get_font_file_stream_acc(font_file);
        let Some(font_file) = &self.font_file else {
            return;
        };

        if !self
            .font
            .load_face_zero_from_span(font_file.get_span(), is_vert_writing, key)
        {
            self.purge_font_file();
        }
    }

    /// `CPDF_Font::GetFontWeight`
    pub(crate) fn get_font_weight(&self) -> Option<i32> {
        if self.font_weight.is_some() {
            return self.font_weight;
        }
        if self.stem_v < 140 {
            self.stem_v.checked_mul(5)
        } else {
            self.stem_v.checked_mul(4)?.checked_add(140)
        }
    }

    /// `CPDF_Font::FallbackFontFromCharcode`, and the font that
    /// `GetFontFallback` gives for the result.
    fn font_fallback(&self, is_true_type: bool, is_vert_writing: bool) -> &fxge::Font {
        self.font_fallback.get_or_init(|| {
            let mut font = fxge::Font::new();
            font.load_subst_face(
                &self.font_mgr,
                &ByteString::from("Arial"),
                is_true_type,
                self.flags,
                self.stem_v.checked_mul(5).unwrap_or(FONT_WEIGHT_NORMAL),
                self.italic_angle,
                CodePage::DefAnsi,
                is_vert_writing,
            );
            font
        })
    }
}

impl Drop for FontBase {
    /// `CPDF_Font::~CPDF_Font`. `will_be_destroyed_` is not needed: there is
    /// no document to be had from the handle while it is being dropped.
    fn drop(&mut self) {
        self.purge_font_file();
    }
}

/// The virtual functions of `CPDF_Font`, with their bodies in that class.
pub(crate) trait FontImpl {
    fn base(&self) -> &FontBase;

    /// `CPDF_Font::IsEmbedded`
    fn is_embedded(&self) -> bool {
        self.base().font_file.is_some()
    }

    fn is_vert_writing(&self) -> bool {
        self.base().font.is_vertical()
    }

    fn is_unicode_compatible(&self) -> bool;

    fn get_next_char(&self, string: &[u8], offset: &mut usize) -> u32 {
        let Some(&last) = string.last() else {
            return 0;
        };
        match string.get(*offset) {
            Some(&byte) => {
                *offset += 1;
                byte.into()
            }
            None => last.into(),
        }
    }

    fn count_char(&self, string: &[u8]) -> usize {
        string.len()
    }

    fn append_char(&self, str: &mut ByteString, charcode: u32) {
        *str += ByteString::from_char(charcode as u8);
    }

    /// The glyph, and whether it is one for vertical writing.
    fn glyph_from_char_code(&self, charcode: u32) -> (u32, bool);

    fn unicode_from_char_code(&self, charcode: u32) -> Vec<u32> {
        self.base().unicode_from_char_code(charcode)
    }

    fn char_code_from_unicode(&self, unicode: u32) -> Option<u32> {
        self.base().char_code_from_unicode(unicode)
    }

    fn has_font_widths(&self) -> bool {
        true
    }

    fn get_char_width(&self, charcode: u32) -> i32;

    fn get_char_bbox(&self, charcode: u32) -> Rect;
}

/// `CPDF_Font::CheckFontMetrics`
pub(crate) fn check_font_metrics(font: &dyn FontImpl) {
    let base = font.base();
    let mut bbox = base.font_bbox.get();
    if bbox == Rect::default() {
        if let Some(face) = base.font.get_face() {
            // Note that the box is deliberately flipped.
            let raw_bbox = face.get_bbox();
            let upem = face.get_units_per_em();
            bbox.left = normalize_font_metric(raw_bbox.left.into(), upem);
            bbox.bottom = normalize_font_metric(raw_bbox.top.into(), upem);
            bbox.right = normalize_font_metric(raw_bbox.right.into(), upem);
            bbox.top = normalize_font_metric(raw_bbox.bottom.into(), upem);
            let ascender = normalize_font_metric(face.get_ascender().into(), upem);
            let descender = normalize_font_metric(face.get_descender().into(), upem);
            base.ascent.set(ascender);
            base.descent.set(descender);
        } else {
            let mut first = true;
            for i in 0..256 {
                let rect = font.get_char_bbox(i);
                if rect.left == rect.right {
                    continue;
                }
                if first {
                    bbox = rect;
                    first = false;
                } else {
                    bbox.left = bbox.left.min(rect.left);
                    bbox.top = bbox.top.max(rect.top);
                    bbox.right = bbox.right.max(rect.right);
                    bbox.bottom = bbox.bottom.min(rect.bottom);
                }
            }
        }
        base.font_bbox.set(bbox);
    }
    if base.ascent.get() == 0 && base.descent.get() == 0 {
        let rect = font.get_char_bbox(b'A'.into());
        base.ascent.set(if rect.bottom == rect.top {
            bbox.top
        } else {
            rect.top
        });
        let rect = font.get_char_bbox(b'g'.into());
        base.descent.set(if rect.bottom == rect.top {
            bbox.bottom
        } else {
            rect.bottom
        });
    }
}

/// A name as a C string: up to the first zero byte.
pub(crate) fn c_str(name: &[u8]) -> &[u8] {
    name.split(|&b| b == 0).next().unwrap_or(&[])
}

/// `CPDF_Font::GetAdobeCharName`: the glyph name of a code: that of
/// `/Differences`, or of the encoding.
pub(crate) fn get_adobe_char_name(
    base_encoding: FontEncoding,
    charnames: &[ByteString],
    charcode: u32,
) -> Option<&[u8]> {
    let charcode = u8::try_from(charcode).ok()?;
    if let Some(name) = charnames.get(usize::from(charcode))
        && !name.is_empty()
    {
        return Some(c_str(name.as_bytes()));
    }
    // There are no names for `FontEncoding::Builtin`.
    char_name_from_predefined_char_set(base_encoding, charcode).map(str::as_bytes)
}

/// `CPDF_Font::UseTTCharmapUnicode`: tries to select any Unicode character
/// map.
pub(crate) fn use_tt_charmap_unicode(face: &Face) -> bool {
    let mut charmap_unicode_index = None;
    let mut charmap_mssymbol_found = false;
    for i in 0..face.get_char_map_count() {
        match char_map_id_pair(face, i) {
            WINDOWS_UNICODE_CHAR_MAP => {
                face.set_char_map_by_index(i);
                return true;
            }
            WINDOWS_SYMBOL_CHAR_MAP => {
                charmap_mssymbol_found = true;
                continue;
            }
            _ => {}
        }
        if charmap_unicode_index.is_none()
            && face.get_char_map_encoding_by_index(i) == fxge::FontEncoding::Unicode
        {
            charmap_unicode_index = Some(i);
        }
    }
    if let Some(index) = charmap_unicode_index
        && !charmap_mssymbol_found
    {
        face.set_char_map_by_index(index);
        return true;
    }
    false
}

/// `CFX_Face::CharMapIdPair`: the platform and the encoding of a character
/// map.
pub(crate) type CharMapIdPair = (u16, u16);
/// `CFX_Face::kMacRomanCharMapIdPair`
pub(crate) const MAC_ROMAN_CHAR_MAP: CharMapIdPair = (1, 0);
/// `CFX_Face::kWindowsSymbolCharMapIdPair`
pub(crate) const WINDOWS_SYMBOL_CHAR_MAP: CharMapIdPair = (3, 0);
/// `CFX_Face::kWindowsUnicodeCharMapIdPair`
pub(crate) const WINDOWS_UNICODE_CHAR_MAP: CharMapIdPair = (3, 1);

fn char_map_id_pair(face: &Face, index: usize) -> CharMapIdPair {
    let pair = face.get_char_map_id_pair_by_index(index);
    (pair.platform_id, pair.encoding_id)
}

/// `CPDF_Font::UseTTCharmap`
pub(crate) fn use_tt_charmap(face: &Face, charmap_id_pair: CharMapIdPair) -> bool {
    let found =
        (0..face.get_char_map_count()).find(|&i| char_map_id_pair(face, i) == charmap_id_pair);
    if let Some(index) = found {
        face.set_char_map_by_index(index);
    }
    found.is_some()
}

/// `CPDF_Font`: a font of a PDF file.
///
/// - **Text strings**: [`get_next_char`](Self::get_next_char) takes a string
///   apart into character codes, which all other methods take.
/// - **Characters**: [`unicode_from_char_code`](Self::unicode_from_char_code)
///   and [`char_code_from_unicode`](Self::char_code_from_unicode).
/// - **Measures**, in thousandths of an em:
///   [`get_char_width`](Self::get_char_width),
///   [`get_char_bbox`](Self::get_char_bbox),
///   [`get_type_ascent`](Self::get_type_ascent). For vertical writing (see
///   [`is_vert_writing`](Self::is_vert_writing)) also
///   [`CidFont::get_vert_width`] and [`CidFont::get_vert_origin`].
/// - **Drawing**: [`get_char_pos_list`](Self::get_char_pos_list) gives the
///   glyphs of a text and where they go, to be drawn with
///   [`get_font`](Self::get_font) or
///   [`get_font_fallback`](Self::get_font_fallback). The glyphs of a Type 3
///   font are drawn by [`Type3Font::load_char`] instead.
#[allow(
    clippy::large_enum_variant,
    reason = "always behind an `Rc`, and all variants are of some kilobytes"
)]
#[non_exhaustive]
pub enum Font {
    Type1(Type1Font),
    TrueType(TrueTypeFont),
    Type3(Type3Font),
    /// A Type 0 font with its one CIDFont, or a TrueType font that is known
    /// to be Chinese by its name.
    Cid(CidFont),
}

impl fmt::Debug for Font {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Font::Type1(_) => "Type1",
            Font::TrueType(_) => "TrueType",
            Font::Type3(_) => "Type3",
            Font::Cid(_) => "Cid",
        };
        f.debug_struct(name)
            .field("base_font_name", &self.get_base_font_name())
            .field("embedded", &self.is_embedded())
            .finish_non_exhaustive()
    }
}

impl Font {
    /// `kInvalidCharCode`: a code that is no character. In the arrays of
    /// [`get_char_pos_list`](Self::get_char_pos_list) it stands for a kerning
    /// value between characters. Methods that give a code return `None`
    /// instead.
    pub const INVALID_CHAR_CODE: u32 = u32::MAX;

    /// `CPDF_Font::Create`: the font of a font dictionary. `None` if it has
    /// a `/Type0` that cannot be read.
    ///
    /// - `font_mgr` finds the font that stands for one that is not in the
    ///   file. The font holds on to it.
    /// - `form_factory` is only required for Type 3 fonts; without it their
    ///   glyphs have no content. Without a document, which is not kept
    ///   alive by the font, they have none either.
    ///
    /// This makes a new font each time. Users of a document's fonts are to
    /// ask its page data (`CPDF_DocPageData::GetFont`), which keeps them.
    pub fn create(
        doc: Option<&Rc<Document>>,
        font_dict: Rc<Dictionary>,
        font_mgr: &Rc<FontMgr>,
        form_factory: Option<Rc<dyn FormFactoryIface>>,
    ) -> Option<Rc<Font>> {
        let subtype = font_dict.get_byte_string_for("Subtype");
        let base = FontBase::new(
            doc.map_or_else(Weak::new, Rc::downgrade),
            Rc::clone(&font_dict),
            Rc::clone(font_mgr),
        );
        let font = match subtype.as_bytes() {
            b"TrueType" => {
                let name = base.base_font_name.as_bytes();
                let is_chinese = CHINESE_FONT_NAMES.iter().any(|tag| name.starts_with(tag))
                    && !font_dict
                        .get_dict_for("FontDescriptor")
                        .is_some_and(|font_desc| font_desc.key_exist("FontFile2"));
                if is_chinese {
                    Font::Cid(CidFont::load(base)?)
                } else {
                    Font::TrueType(TrueTypeFont::load(base))
                }
            }
            b"Type3" => Font::Type3(Type3Font::load(base, form_factory)),
            b"Type0" => Font::Cid(CidFont::load(base)?),
            _ => Font::Type1(Type1Font::load(base)),
        };
        Some(Rc::new(font))
    }

    fn imp(&self) -> &dyn FontImpl {
        match self {
            Font::Type1(font) => font.imp(),
            Font::TrueType(font) => font.imp(),
            Font::Type3(font) => font,
            Font::Cid(font) => font,
        }
    }

    fn base(&self) -> &FontBase {
        self.imp().base()
    }

    /// `AsType1Font`. A font of an unknown type counts as one.
    pub fn as_type1_font(&self) -> Option<&Type1Font> {
        match self {
            Font::Type1(font) => Some(font),
            _ => None,
        }
    }

    /// `AsTrueTypeFont`
    pub fn as_true_type_font(&self) -> Option<&TrueTypeFont> {
        match self {
            Font::TrueType(font) => Some(font),
            _ => None,
        }
    }

    /// `AsType3Font`
    pub fn as_type3_font(&self) -> Option<&Type3Font> {
        match self {
            Font::Type3(font) => Some(font),
            _ => None,
        }
    }

    /// `AsCIDFont`
    pub fn as_cid_font(&self) -> Option<&CidFont> {
        match self {
            Font::Cid(font) => Some(font),
            _ => None,
        }
    }

    /// `IsType1Font`
    pub fn is_type1_font(&self) -> bool {
        self.as_type1_font().is_some()
    }

    /// `IsTrueTypeFont`
    pub fn is_true_type_font(&self) -> bool {
        self.as_true_type_font().is_some()
    }

    /// `IsType3Font`
    pub fn is_type3_font(&self) -> bool {
        self.as_type3_font().is_some()
    }

    /// `IsCIDFont`
    pub fn is_cid_font(&self) -> bool {
        self.as_cid_font().is_some()
    }

    /// `WillBeDestroyed`: to be called for each font of a document that is
    /// being closed. Drops the contents of the glyphs of a Type 3 font, for
    /// these may hold the font itself.
    pub fn will_be_destroyed(&self) {
        if let Font::Type3(font) = self {
            font.will_be_destroyed();
        }
    }

    /// `IsVertWriting`
    pub fn is_vert_writing(&self) -> bool {
        self.imp().is_vert_writing()
    }

    /// `IsUnicodeCompatible`: whether the codes of the font can be turned
    /// into characters without a `/ToUnicode`.
    pub fn is_unicode_compatible(&self) -> bool {
        self.imp().is_unicode_compatible()
    }

    /// `GetNextChar`: the character code at `offset` of a string, which is
    /// moved behind it. Call it while `offset` is less than the length of
    /// the string; there it always moves on.
    pub fn get_next_char(&self, string: &[u8], offset: &mut usize) -> u32 {
        self.imp().get_next_char(string, offset)
    }

    /// `CountChar`: the number of character codes in a string.
    pub fn count_char(&self, string: &[u8]) -> usize {
        self.imp().count_char(string)
    }

    /// `AppendChar`: writes a character code to a string.
    pub fn append_char(&self, str: &mut ByteString, charcode: u32) {
        self.imp().append_char(str, charcode);
    }

    /// `GlyphFromCharCode`: the glyph of a character code in
    /// [`get_font`](Self::get_font), and
    /// [`Face::INVALID_GLYPH_INDEX`] if there is none.
    pub fn glyph_from_char_code(&self, charcode: u32) -> u32 {
        self.imp().glyph_from_char_code(charcode).0
    }

    /// `GlyphFromCharCode` with its `pVertGlyph`: the glyph, and whether it
    /// is a form of it for vertical writing.
    pub fn glyph_from_char_code_vert(&self, charcode: u32) -> (u32, bool) {
        self.imp().glyph_from_char_code(charcode)
    }

    /// `UnicodeFromCharCode`: the text of a character code, empty if it is
    /// not known.
    ///
    /// A surrogate pair is one character here and a single surrogate is
    /// U+FFFD, as in
    /// [`ToUnicodeMap::lookup`](crate::ToUnicodeMap::lookup).
    pub fn unicode_from_char_code(&self, charcode: u32) -> String {
        crate::to_unicode_map::to_string(&self.unicode_from_char_code_wide(charcode))
    }

    /// `UnicodeFromCharCode`, with the `wchar_t`s that the `WideString` has
    /// in PDFium on Linux and macOS. A character above U+FFFF from a
    /// `/ToUnicode` is two of them.
    pub fn unicode_from_char_code_wide(&self, charcode: u32) -> Vec<u32> {
        self.imp().unicode_from_char_code(charcode)
    }

    /// `CharCodeFromUnicode`
    pub fn char_code_from_unicode(&self, unicode: u32) -> Option<u32> {
        self.imp().char_code_from_unicode(unicode)
    }

    /// `HasFontWidths`: whether the widths are those of the file, and not of
    /// the font program.
    pub fn has_font_widths(&self) -> bool {
        self.imp().has_font_widths()
    }

    /// `GetCharWidth`, in thousandths of an em.
    pub fn get_char_width(&self, charcode: u32) -> i32 {
        self.imp().get_char_width(charcode)
    }

    /// `GetCharBBox`: the bounding box of a character in thousandths of an
    /// em. `top` is the upper edge and the greater value.
    pub fn get_char_bbox(&self, charcode: u32) -> Rect {
        self.imp().get_char_bbox(charcode)
    }

    /// `ShouldUseFont`: false if the glyph is to come from the
    /// [fallback font](Self::get_font_fallback).
    pub fn should_use_font(&self, glyph_id: u32, has_to_unicode: bool) -> bool {
        // Check for invalid glyph ID.
        if glyph_id == Face::INVALID_GLYPH_INDEX {
            return false;
        }
        if self.is_embedded() {
            return true;
        }
        if !self.is_true_type_font() {
            return true;
        }

        // For non-embedded TrueType fonts, a glyph ID of 0 may be invalid.
        //
        // When a "ToUnicode" entry exists in the font dictionary, it
        // indicates a "ToUnicode" mapping file is used to convert from CIDs
        // (which begins at decimal 0) to Unicode code. (See ToUnicode
        // Mapping File Tutorial - Adobe
        // https://www.adobe.com/content/dam/acom/en/devnet/acrobat/pdfs/5411.ToUnicode.pdf
        // and
        // https://www.freetype.org/freetype2/docs/tutorial/step1.html#section-6)
        glyph_id != 0 || has_to_unicode
    }

    /// `ShouldApplyGlyphSpacingHeuristic`
    fn should_apply_glyph_spacing_heuristic(
        &self,
        current_font: &fxge::Font,
        is_vertical_writing: bool,
    ) -> bool {
        if is_vertical_writing || self.is_embedded() || !self.has_font_widths() {
            return false;
        }

        // Skip if we loaded a standard alternate font.
        // example: Helvetica -> Arial
        let mut base_font_name = self.get_base_font_name().clone();
        base_font_name.make_lower();
        if StandardFont::get_standard_font_index(base_font_name.as_bytes()).is_some() {
            return false;
        }

        current_font.get_subst_font().is_some_and(|subst_font| {
            !subst_font.is_built_in_generic_font()
                && !subst_font.is_actual_font_loaded(&base_font_name)
        })
    }

    /// `GetCharPosList`: the glyphs of a text and where they go, in the text
    /// space of a line that starts at the origin.
    ///
    /// `char_codes` may have [`INVALID_CHAR_CODE`](Self::INVALID_CHAR_CODE)
    /// in it, which gives no glyph; `char_pos` has the position of each code
    /// along the line. A glyph whose `fallback_font_position` is -1 is one of
    /// [`get_font`](Self::get_font), others are of
    /// [`get_font_fallback`](Self::get_font_fallback).
    pub fn get_char_pos_list(
        &self,
        char_codes: &[u32],
        char_pos: &[f32],
        font_size: f32,
    ) -> Vec<TextCharPos> {
        let mut results = Vec::with_capacity(char_codes.len());

        let cid_font = self.as_cid_font();
        let is_vertical_writing = cid_font.is_some() && self.is_vert_writing();
        let has_to_unicode = self.get_font_dict().get_stream_for("ToUnicode").is_some();
        for (i, &char_code) in char_codes.iter().enumerate() {
            if char_code == Self::INVALID_CHAR_CODE {
                continue;
            }

            let mut text_char_pos = TextCharPos {
                is_cid_font: cid_font.is_some(),
                ..TextCharPos::default()
            };
            let unicode = self.unicode_from_char_code_wide(char_code);
            text_char_pos.unicode = unicode.first().copied().unwrap_or(char_code);
            let (glyph_id, is_vertical_glyph) = self.glyph_from_char_code_vert(char_code);
            text_char_pos.glyph_index = glyph_id;
            let current_font;
            if self.should_use_font(glyph_id, has_to_unicode) {
                current_font = self.get_font();
                text_char_pos.fallback_font_position = -1;
            } else {
                let fallback_position = self.fallback_font_from_charcode(char_code);
                current_font = self.font_fallback();
                text_char_pos.fallback_font_position = fallback_position;
                text_char_pos.glyph_index =
                    self.fallback_glyph_from_charcode(fallback_position, char_code);
            }

            if !self.is_embedded() && !self.is_cid_font() {
                text_char_pos.font_char_width = self.get_char_width(char_code);
            }

            text_char_pos.origin = PointF::new(char_pos.get(i).copied().unwrap_or(0.0), 0.0);

            let mut scaling_factor = 1.0;
            if self.should_apply_glyph_spacing_heuristic(current_font, is_vertical_writing) {
                let pdf_glyph_width = self.get_char_width(char_code);
                let font_glyph_width = current_font.get_glyph_width(text_char_pos.glyph_index);
                if font_glyph_width != 0 && pdf_glyph_width > font_glyph_width.saturating_add(1) {
                    // Move the initial x position by half of the excess
                    // (transformed to text space coordinates).
                    text_char_pos.origin.x +=
                        pdf_glyph_width.wrapping_sub(font_glyph_width) as f32 * font_size / 2000.0;
                } else if pdf_glyph_width != 0
                    && font_glyph_width != 0
                    && pdf_glyph_width < font_glyph_width
                {
                    scaling_factor = pdf_glyph_width as f32 / font_glyph_width as f32;
                    text_char_pos.adjust_matrix = [scaling_factor, 0.0, 0.0, 1.0];
                    text_char_pos.glyph_adjust = true;
                }
            }

            if let Some(cid_font) = cid_font {
                let cid = cid_font.cid_from_char_code(char_code);
                if is_vertical_writing {
                    text_char_pos.origin = PointF::new(0.0, text_char_pos.origin.x);

                    let vertical_origin = cid_font.get_vert_origin(cid);
                    text_char_pos.origin.x -= font_size * f32::from(vertical_origin.x) / 1000.0;
                    text_char_pos.origin.y -= font_size * f32::from(vertical_origin.y) / 1000.0;
                }

                if let Some(cid_transform) = cid_font.get_cid_transform(cid)
                    && !is_vertical_glyph
                {
                    let to_float = CidFont::cid_transform_to_float;
                    text_char_pos.adjust_matrix = [
                        to_float(cid_transform.a) * scaling_factor,
                        to_float(cid_transform.b) * scaling_factor,
                        to_float(cid_transform.c),
                        to_float(cid_transform.d),
                    ];
                    text_char_pos.origin.x += to_float(cid_transform.e) * font_size;
                    text_char_pos.origin.y += to_float(cid_transform.f) * font_size;
                    text_char_pos.glyph_adjust = true;
                }
            }
            results.push(text_char_pos);
        }

        results
    }

    /// `GetBaseFontName`: the `/BaseFont`, without the prefix of a subset if
    /// the font is embedded and simple; the usual name of a standard font.
    pub fn get_base_font_name(&self) -> &ByteString {
        &self.base().base_font_name
    }

    /// `GetSubstFontCharset`: `None` if no font stands for this one.
    pub fn get_subst_font_charset(&self) -> Option<Charset> {
        Some(self.get_font().get_subst_font()?.get_charset())
    }

    /// `IsEmbedded`: whether the font program is in the file (and can be
    /// read), or the font is a Type 3 font.
    pub fn is_embedded(&self) -> bool {
        self.imp().is_embedded()
    }

    /// `GetFontDict`, `GetMutableFontDict`
    pub fn get_font_dict(&self) -> &Rc<Dictionary> {
        &self.base().font_dict
    }

    /// `GetFontDictObjNum`
    pub fn get_font_dict_obj_num(&self) -> u32 {
        self.get_font_dict().get_obj_num()
    }

    /// `FontDictIs`
    pub fn font_dict_is(&self, that: &Rc<Dictionary>) -> bool {
        Rc::ptr_eq(self.get_font_dict(), that)
    }

    /// `IsStandardFont`: whether this is one of the 14 standard fonts, and
    /// not embedded.
    pub fn is_standard_font(&self) -> bool {
        self.as_type1_font().is_some_and(Type1Font::is_base14_font) && !self.is_embedded()
    }

    /// `HasFace`
    pub fn has_face(&self) -> bool {
        self.get_font().has_face()
    }

    /// `GetFontBBox`, in thousandths of an em. `top` is the upper edge and
    /// the greater value.
    pub fn get_font_bbox(&self) -> Rect {
        self.base().font_bbox.get()
    }

    /// `GetTypeAscent`, in thousandths of an em.
    pub fn get_type_ascent(&self) -> i32 {
        self.base().ascent.get()
    }

    /// `GetTypeDescent`, in thousandths of an em; as a rule negative.
    pub fn get_type_descent(&self) -> i32 {
        self.base().descent.get()
    }

    /// `GetStringWidth`: the width of a string of character codes, in
    /// thousandths of an em.
    pub fn get_string_width(&self, string: &[u8]) -> i32 {
        let mut offset = 0;
        let mut width = 0_i32;
        while offset < string.len() {
            let charcode = self.get_next_char(string, &mut offset);
            width = width.wrapping_add(self.get_char_width(charcode));
        }
        width
    }

    fn font_fallback(&self) -> &fxge::Font {
        self.base()
            .font_fallback(self.is_true_type_font(), self.is_vert_writing())
    }

    /// `FallbackFontFromCharcode`: the position of the fallback font for a
    /// code. It is the same one for all, and loaded by this.
    pub fn fallback_font_from_charcode(&self, _charcode: u32) -> i32 {
        self.font_fallback();
        0
    }

    /// `FallbackGlyphFromCharcode`: the glyph of a character code in the
    /// fallback font, and [`Face::INVALID_GLYPH_INDEX`] if there is none.
    pub fn fallback_glyph_from_charcode(&self, fallback_font: i32, charcode: u32) -> u32 {
        let Some(font) = self.get_font_fallback(fallback_font) else {
            return Face::INVALID_GLYPH_INDEX;
        };
        let unicode = self.unicode_from_char_code_wide(charcode);
        let unicode = unicode.first().copied().unwrap_or(charcode);
        match font.get_char_index(unicode) {
            0 => Face::INVALID_GLYPH_INDEX,
            glyph => glyph,
        }
    }

    /// `GetFontFlags`: the `/Flags` of the font descriptor, or what stands
    /// for them, with `FONT_USE_EXTERN_ATTR`.
    pub fn get_font_flags(&self) -> u32 {
        self.base().flags
    }

    /// `GetItalicAngle`: never positive.
    pub fn get_italic_angle(&self) -> i32 {
        self.base().italic_angle
    }

    /// `GetFontWeight`. Note that the value may be outside the normal range
    /// of 100 to 900.
    pub fn get_font_weight(&self) -> Option<i32> {
        self.base().get_font_weight()
    }

    /// `GetDocument`: `None` for stock fonts, and once the document is
    /// gone.
    pub fn get_document(&self) -> Option<Rc<Document>> {
        self.base().document.upgrade()
    }

    /// `GetFont`: the font program that the glyphs come from.
    pub fn get_font(&self) -> &fxge::Font {
        &self.base().font
    }

    /// `GetFontFallback`: `None` if no fallback font was needed yet.
    pub fn get_font_fallback(&self, position: i32) -> Option<&fxge::Font> {
        if position != 0 {
            return None;
        }
        self.base().font_fallback.get()
    }

    /// `GetResourceName`
    pub fn get_resource_name(&self) -> ByteString {
        self.base().resource_name.borrow().clone()
    }

    /// `SetResourceName`
    pub fn set_resource_name(&self, name: ByteString) {
        *self.base().resource_name.borrow_mut() = name;
    }
}

#[cfg(test)]
#[path = "font_tests.rs"]
mod tests;
