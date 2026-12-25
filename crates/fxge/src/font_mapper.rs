// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/cfx_fontmapper.cpp, cfx_fontmapper.h

//! Finds a font for a font name: one of the computer that has the name or
//! one like it, or one of those that are built in.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use fxcrt::ByteString;
use fxcrt::codepage::{Charset, CodePage, char_set_is_cjk, get_charset_from_code_page};

use crate::font_face::Face;
use crate::font_standard::StandardFont;
use crate::font_subst::SubstFont;
use crate::font_system_info::{FontHandle, SystemFontInfo, TABLE_NAME, TABLE_NONE, TABLE_TTCF};
use crate::font_util::{
    FONT_PITCH_FAMILY_FIXED, FONT_PITCH_FAMILY_ROMAN, FONT_PITCH_FAMILY_SCRIPT,
    FONT_STYLE_FORCE_BOLD, FONT_STYLE_ITALIC, FONT_STYLE_NORMAL, FONT_STYLE_SYMBOLIC,
    FONT_USE_EXTERN_ATTR, FONT_WEIGHT_BOLD, FONT_WEIGHT_EXTRA_BOLD, FONT_WEIGHT_NORMAL,
    font_family_is_roman, font_style_is_fixed_pitch, font_style_is_force_bold,
    font_style_is_italic, font_style_is_script, font_style_is_serif, font_style_is_symbolic,
    get_name_from_tt, get_ttc_index, maybe_remove_subsetted_font_prefix,
};

/// `kAltFontFamilies`: font names and the families they belong to.
const ALT_FONT_FAMILIES: [(&str, &str); 3] = [
    ("AGaramondPro", "Adobe Garamond Pro"),
    ("BankGothicBT-Medium", "BankGothic Md BT"),
    ("ForteMT", "Forte"),
];

/// `kNarrowFamily`
const NARROW_FAMILY: &str = if cfg!(target_os = "linux") {
    "LiberationSansNarrow"
} else if cfg!(target_os = "android") {
    "RobotoCondensed"
} else {
    "ArialNarrow"
};

/// `TT_NormalizeName`
fn tt_normalize_name(name: &ByteString) -> ByteString {
    let mut norm = name.clone();
    norm.remove(b' ');
    norm.remove(b'-');
    norm.remove(b',');
    if let Some(pos) = norm.find("+")
        && pos != 0
    {
        norm = norm.first(pos);
    }
    norm.make_lower();
    norm
}

/// `GetFontFamily`
fn get_font_family(style: u32, fontname: &ByteString) -> Option<&'static str> {
    if fontname.contains("Script") {
        if font_style_is_force_bold(style) {
            return Some("ScriptMTBold");
        }
        if fontname.contains("Palace") {
            return Some("PalaceScriptMT");
        } else if fontname.contains("French") {
            return Some("FrenchScriptMT");
        } else if fontname.contains("FreeStyle") {
            return Some("FreeStyleScript");
        }
        return None;
    }
    ALT_FONT_FAMILIES
        .iter()
        .find(|(font_name, _)| fontname.contains(*font_name))
        .map(|(_, font_family)| *font_family)
}

/// `ParseStyle`: up to the next comma.
fn parse_style(style: &[u8], start: usize) -> &[u8] {
    let region = style.get(start..).unwrap_or(&[]);
    region.split(|&ch| ch == b',').next().unwrap_or(&[])
}

/// `kFontStyles`
const FONT_STYLES: [(&[u8], u32); 5] = [
    (b"Regular", FONT_STYLE_NORMAL),
    (b"Reg", FONT_STYLE_NORMAL),
    (b"BoldItalic", FONT_STYLE_FORCE_BOLD | FONT_STYLE_ITALIC),
    (b"Italic", FONT_STYLE_ITALIC),
    (b"Bold", FONT_STYLE_FORCE_BOLD),
];

/// `GetStyleType`: the style that the name starts with, or ends with for
/// `reverse_search`: how long it is, and its flags.
fn get_style_type(font_name: &[u8], reverse_search: bool) -> Option<(usize, u32)> {
    FONT_STYLES
        .iter()
        .find(|(name, _)| {
            if reverse_search {
                font_name.ends_with(name)
            } else {
                font_name.starts_with(name)
            }
        })
        .map(|(name, style)| (name.len(), *style))
}

/// `ParseStyles`: adds the styles in `style_str` to `weight` and `style`.
/// True if it has something that is not a style.
fn parse_styles(
    style_str: &ByteString,
    is_style_available: &mut bool,
    weight: &mut i32,
    style: &mut u32,
) -> bool {
    let mut i = 0;
    let mut is_first_item = true;
    while i < style_str.get_length() {
        let buf = parse_style(style_str, i);
        let style_result = get_style_type(buf, false);
        if (i != 0 && !*is_style_available) || (i == 0 && style_result.is_none()) {
            return true;
        }

        let parsed_style = match style_result {
            Some((_, style)) => {
                *is_style_available = true;
                style
            }
            None => FONT_STYLE_NORMAL,
        };

        if font_style_is_force_bold(parsed_style) {
            // If we're already bold, then we're double bold, use special
            // weight.
            if font_style_is_force_bold(*style) {
                *weight = FONT_WEIGHT_EXTRA_BOLD;
            } else {
                *weight = FONT_WEIGHT_BOLD;
                *style |= FONT_STYLE_FORCE_BOLD;
            }

            is_first_item = false;
        }
        if font_style_is_italic(parsed_style) && font_style_is_force_bold(parsed_style) {
            *style |= FONT_STYLE_ITALIC;
        } else if font_style_is_italic(parsed_style) {
            if !is_first_item {
                return true;
            }

            *style |= FONT_STYLE_ITALIC;
            break;
        }
        i += buf.len() + 1;
    }
    false
}

/// `CheckSupportThirdPartFont`
fn check_support_third_part_font(name: &ByteString, pitch_family: &mut u32) -> bool {
    if name != "MyriadPro" {
        return false;
    }
    *pitch_family &= !FONT_PITCH_FAMILY_ROMAN;
    true
}

/// `GetStyleFromBaseFont`
fn get_style_from_base_font(base_font: StandardFont) -> u32 {
    let mut style = FONT_STYLE_NORMAL;
    if (base_font as u8) < StandardFont::Symbol as u8 {
        let pos = base_font as u8 % 4;
        if pos == 1 || pos == 2 {
            style |= FONT_STYLE_FORCE_BOLD;
        }
        if pos / 2 != 0 {
            style |= FONT_STYLE_ITALIC;
        }
    }
    style
}

/// `GetPitchFamilyFromBaseFont`
fn get_pitch_family_from_base_font(base_font: StandardFont) -> u32 {
    match base_font as u8 {
        0..4 => FONT_PITCH_FAMILY_FIXED,
        4..8 => 0,
        _ => FONT_PITCH_FAMILY_ROMAN,
    }
}

/// `GetPitchFamilyFromFlags`
fn get_pitch_family_from_flags(flags: u32) -> u32 {
    let mut pitch_family = 0;
    if font_style_is_serif(flags) {
        pitch_family |= FONT_PITCH_FAMILY_ROMAN;
    }
    if font_style_is_script(flags) {
        pitch_family |= FONT_PITCH_FAMILY_SCRIPT;
    }
    if font_style_is_fixed_pitch(flags) {
        pitch_family |= FONT_PITCH_FAMILY_FIXED;
    }
    pitch_family
}

/// `AdjustBaseFontForStyle`
fn adjust_base_font_for_style(base_font: StandardFont, style: u32) -> StandardFont {
    // `IsStylableBaseFont`
    if !matches!(
        base_font,
        StandardFont::Courier | StandardFont::Helvetica | StandardFont::Times
    ) {
        return base_font;
    }
    let offset = match (font_style_is_force_bold(style), font_style_is_italic(style)) {
        (true, true) => 2,
        (true, false) => 1,
        (false, true) => 3,
        (false, false) => 0,
    };
    StandardFont::ALL[base_font as usize + offset]
}

/// `GetCharset`
fn get_charset(code_page: CodePage, base_font: Option<StandardFont>, flags: u32) -> Charset {
    if code_page != CodePage::DefAnsi {
        return get_charset_from_code_page(code_page);
    }
    if font_style_is_symbolic(flags) && base_font.is_none() {
        return Charset::Symbol;
    }
    Charset::Ansi
}

/// `GetSubstName`
fn get_subst_name(name: &ByteString, is_truetype: bool) -> ByteString {
    let mut subst_name = name.clone();
    if is_truetype && name.front() == b'@' {
        subst_name.delete(0, 1);
    } else {
        subst_name.remove(b' ');
    }
    maybe_remove_subsetted_font_prefix(&mut subst_name);
    match StandardFont::get_standard_font_index(&subst_name) {
        Some(std_font) => std_font.get_canonical_font_name(),
        None => subst_name,
    }
}

/// `GetFontNameFromFace`
fn get_font_name_from_face(face: &Face) -> ByteString {
    let mut family_name = face.get_family_name();
    if family_name.is_empty() {
        return family_name;
    }

    let style_name = face.get_style_name();
    if !style_name.is_empty() && style_name != "Regular" {
        family_name += " ";
        family_name += &style_name;
    }
    family_name
}

/// `IsNarrowFontName`
fn is_narrow_font_name(name: &ByteString) -> bool {
    ["Narrow", "Condensed"]
        .iter()
        .any(|font| name.find(*font).is_some_and(|pos| pos != 0))
}

/// `GetChecksumFromTT`
fn get_checksum_from_tt(font_data: &[u8]) -> u32 {
    font_data[..font_data.len().min(1024)]
        .as_chunks()
        .0
        .iter()
        .fold(0u32, |sum, bytes| {
            sum.wrapping_add(u32::from_be_bytes(*bytes))
        })
}

/// `ScopedFontDeleter`
struct ScopedFontDeleter<'a> {
    font_info: &'a dyn SystemFontInfo,
    font: FontHandle,
}

impl Drop for ScopedFontDeleter<'_> {
    fn drop(&mut self) {
        self.font_info.delete_font(self.font);
    }
}

/// `CFX_FontMapper::FontCacheEntry`: the bytes of a font file, and the faces
/// of it that are in use.
#[derive(Debug)]
pub struct FontCacheEntry {
    data: Rc<[u8]>,
    /// The original has room for 16 faces, and ends the process for more.
    ttc_faces: RefCell<HashMap<u32, Weak<Face>>>,
}

impl FontCacheEntry {
    fn new(data: Vec<u8>) -> Rc<Self> {
        Rc::new(Self {
            data: data.into(),
            ttc_faces: RefCell::default(),
        })
    }

    /// The face number `face_index`, opened if it is not in use. It keeps
    /// the entry.
    fn get_or_open_face(self: &Rc<Self>, face_index: u32) -> Option<Rc<Face>> {
        let face = self
            .ttc_faces
            .borrow()
            .get(&face_index)
            .and_then(Weak::upgrade);
        if face.is_some() {
            return face;
        }
        let face = Face::new_from_cache_entry(self.clone(), self.data.clone(), face_index)?;
        self.ttc_faces
            .borrow_mut()
            .insert(face_index, Rc::downgrade(&face));
        Some(face)
    }
}

/// `CFX_FontMapper::FaceData`
#[derive(Clone, Debug)]
struct FaceData {
    name: ByteString,
    charset: Charset,
}

/// `CFX_FontMapper`
#[derive(Default)]
pub struct FontMapper {
    list_loaded: bool,
    skip_font_enumeration: bool,
    last_family: ByteString,
    face_array: Vec<FaceData>,
    font_info: Option<Rc<dyn SystemFontInfo>>,
    installed_ttfonts: Vec<ByteString>,
    localized_ttfonts: Vec<(ByteString, ByteString)>,
    standard_faces: [Option<Rc<Face>>; StandardFont::NUM_STANDARD_FONTS],
    generic_sans_face: Option<Rc<Face>>,
    generic_serif_face: Option<Rc<Face>>,
    /// By name, weight and whether the font is italic.
    face_map: HashMap<(ByteString, i32, bool), Weak<FontCacheEntry>>,
    /// By size and checksum.
    ttc_face_map: HashMap<(usize, u32), Weak<FontCacheEntry>>,
}

impl FontMapper {
    /// `CFX_FontMapper()`: without fonts of the computer.
    pub fn new() -> Self {
        Self::default()
    }

    /// `SetSystemFontInfo`
    pub fn set_system_font_info(&mut self, font_info: Rc<dyn SystemFontInfo>) {
        self.list_loaded = false;
        self.font_info = Some(font_info);
    }

    /// `TakeSystemFontInfo`
    pub fn take_system_font_info(&mut self) -> Option<Rc<dyn SystemFontInfo>> {
        self.font_info.take()
    }

    /// `SetSkipFontEnumeration`
    pub fn set_skip_font_enumeration(&mut self, skip: bool) {
        self.skip_font_enumeration = skip;
    }

    /// `GetPSNameFromTT`
    fn get_ps_name_from_tt(font_info: &dyn SystemFontInfo, font: FontHandle) -> ByteString {
        read_font_data(font_info, font, TABLE_NAME)
            .map(|buffer| get_name_from_tt(&buffer, 6))
            .unwrap_or_default()
    }

    /// `AddInstalledFont`
    pub fn add_installed_font(&mut self, name: &ByteString, charset: Charset) {
        let Some(font_info) = self.font_info.clone() else {
            return;
        };

        self.face_array.push(FaceData {
            name: name.clone(),
            charset,
        });
        if *name == self.last_family {
            return;
        }

        let is_localized = name.as_bytes().iter().any(|&ch| ch > 0x80);
        if is_localized {
            let font = font_info
                .get_font(name)
                .or_else(|| font_info.map_font(self, 0, false, Charset::Default, 0, name));
            let Some(font) = font else {
                return;
            };

            let _scoped_font = ScopedFontDeleter {
                font_info: &*font_info,
                font,
            };
            let new_name = Self::get_ps_name_from_tt(&*font_info, font);
            if !new_name.is_empty() {
                self.localized_ttfonts.push((new_name, name.clone()));
            }
        }
        self.installed_ttfonts.push(name.clone());
        self.last_family = name.clone();
    }

    /// `LoadInstalledFonts`
    pub fn load_installed_fonts(&mut self) {
        let Some(font_info) = self.font_info.clone() else {
            return;
        };
        if self.list_loaded {
            return;
        }

        if !self.skip_font_enumeration {
            font_info.enum_font_list(self);
        }
        self.list_loaded = true;
    }

    /// `MatchInstalledFonts`
    fn match_installed_fonts(&mut self, norm_name: &ByteString) -> ByteString {
        self.load_installed_fonts();
        if let Some(font) = self
            .installed_ttfonts
            .iter()
            .rev()
            .find(|font| tt_normalize_name(font) == *norm_name)
        {
            return font.clone();
        }
        self.localized_ttfonts
            .iter()
            .rev()
            .find(|(ps_name, _)| tt_normalize_name(ps_name) == *norm_name)
            .map(|(_, name)| name.clone())
            .unwrap_or_default()
    }

    /// `UseInternalSubst`
    fn use_internal_subst(
        &mut self,
        base_font: Option<StandardFont>,
        weight: i32,
        italic_angle: i32,
        pitch_family: u32,
        subst_font: &mut SubstFont,
    ) -> Option<Rc<Face>> {
        fn open(slot: &mut Option<Rc<Face>>, data: &'static [u8]) -> Option<Rc<Face>> {
            if slot.is_none() {
                *slot = Face::new(data, 0);
            }
            slot.clone()
        }

        if let Some(index) = base_font {
            return open(
                &mut self.standard_faces[index as usize],
                index.get_font_data(),
            );
        }

        subst_font.set_is_built_in_generic_font();
        subst_font.set_italic_angle(italic_angle);
        if weight != 0 {
            subst_font.set_weight(weight);
        }
        if font_family_is_roman(pitch_family) {
            subst_font.use_chrome_serif();
            return open(
                &mut self.generic_serif_face,
                StandardFont::get_generic_serif_font_data(),
            );
        }
        subst_font.set_family("Chrome Sans");
        open(
            &mut self.generic_sans_face,
            StandardFont::get_generic_sans_font_data(),
        )
    }

    /// `UseExternalSubst`
    #[allow(clippy::too_many_arguments)]
    fn use_external_subst(
        &mut self,
        font_info: &dyn SystemFontInfo,
        font: FontHandle,
        subst_name: &ByteString,
        weight: i32,
        is_italic: bool,
        italic_angle: i32,
        mut charset: Charset,
        subst_font: &mut SubstFont,
    ) -> Option<Rc<Face>> {
        let _scoped_font = ScopedFontDeleter { font_info, font };
        let external_face_name = font_info.get_face_name(font);
        let mut face_name = external_face_name
            .clone()
            .unwrap_or_else(|| subst_name.clone());
        if charset == Charset::Default {
            charset = font_info.get_font_charset(font).unwrap_or(charset);
        }
        let ttc_size = font_info.get_font_data(font, TABLE_TTCF, &mut []);
        let font_size = font_info.get_font_data(font, TABLE_NONE, &mut []);
        if font_size == 0 && ttc_size == 0 {
            return None;
        }

        let face = if ttc_size != 0 {
            self.get_cached_ttc_face(font_info, font, ttc_size, font_size)?
        } else {
            self.get_cached_face(font_info, font, &face_name, weight, is_italic, font_size)?
        };

        if external_face_name.is_none() {
            let maybe_face_name = get_font_name_from_face(&face);
            if !maybe_face_name.is_empty() {
                face_name = maybe_face_name;
            }
        }
        subst_font.configure_external_subst(
            &face_name,
            charset,
            weight,
            is_italic,
            italic_angle,
            face.is_bold(),
            face.is_italic(),
        );
        Some(face)
    }

    /// `FindSubstFace`: the face to use for a font named `name`, and in
    /// `subst_font` how to make it look like that font.
    ///
    /// `flags` are the `FONT_STYLE_*` flags of the font, with
    /// [`FONT_USE_EXTERN_ATTR`] if `weight` and `italic_angle` count.
    #[allow(clippy::too_many_arguments)]
    pub fn find_subst_face(
        &mut self,
        name: &ByteString,
        is_truetype: bool,
        flags: u32,
        mut weight: i32,
        mut italic_angle: i32,
        code_page: CodePage,
        subst_font: &mut SubstFont,
    ) -> Option<Rc<Face>> {
        if weight == 0 {
            weight = FONT_WEIGHT_NORMAL;
        }

        if flags & FONT_USE_EXTERN_ATTR == 0 {
            weight = FONT_WEIGHT_NORMAL;
            italic_angle = 0;
        }
        let subst_name = get_subst_name(name, is_truetype);
        if subst_name == "Symbol" && !is_truetype {
            subst_font.set_family("Chrome Symbol");
            subst_font.set_charset(Charset::Symbol);
            return self.use_internal_subst(
                Some(StandardFont::Symbol),
                weight,
                italic_angle,
                0,
                subst_font,
            );
        }
        if subst_name == "ZapfDingbats" {
            subst_font.set_family("Chrome Dingbats");
            subst_font.set_charset(Charset::Symbol);
            return self.use_internal_subst(
                Some(StandardFont::Dingbats),
                weight,
                italic_angle,
                0,
                subst_font,
            );
        }
        let mut family;
        let mut style = ByteString::new();
        let mut has_comma = false;
        let std_font;
        if let Some(pos) = subst_name.find(",") {
            family = subst_name.first(pos);
            std_font = StandardFont::get_standard_font_index(&family);
            if let Some(std_font) = std_font {
                family = std_font.get_canonical_font_name();
            }
            style = subst_name.substr_from(pos + 1);
            has_comma = true;
        } else {
            family = subst_name.clone();
            std_font = StandardFont::get_standard_font_index(&family);
        }

        let mut pitch_family;
        let mut font_style;
        let mut has_hyphen = false;
        let mut base_font = std_font.filter(|font| !font.is_symbolic_font());
        if let Some(base_font) = base_font {
            font_style = get_style_from_base_font(base_font);
            pitch_family = get_pitch_family_from_base_font(base_font);
        } else {
            font_style = FONT_STYLE_NORMAL;
            if !has_comma && let Some(pos) = family.reverse_find(b'-') {
                style = family.substr_from(pos + 1);
                family = family.first(pos);
                has_hyphen = true;
            }
            if !has_hyphen && let Some((len, result_style)) = get_style_type(&family, true) {
                family = family.first(family.get_length() - len);
                font_style |= result_style;
            }
            pitch_family = get_pitch_family_from_flags(flags);
        }

        let old_weight = weight;
        if font_style_is_force_bold(font_style) {
            weight = FONT_WEIGHT_BOLD;
        }

        let mut is_style_available = false;
        if parse_styles(
            &style,
            &mut is_style_available,
            &mut weight,
            &mut font_style,
        ) {
            family = subst_name.clone();
            base_font = None;
        }

        let Some(font_info) = self.font_info.clone() else {
            return self.use_internal_subst(
                base_font,
                old_weight,
                italic_angle,
                pitch_family,
                subst_font,
            );
        };

        let charset = get_charset(code_page, base_font, flags);
        let is_cjk = char_set_is_cjk(charset);
        let mut is_italic = font_style_is_italic(font_style);

        if let Some(maybe_family) = get_font_family(font_style, &family) {
            family = ByteString::from(maybe_family);
        }

        let mut matched = self.match_installed_fonts(&tt_normalize_name(&family));
        if matched.is_empty()
            && family != subst_name
            && !has_comma
            && (!has_hyphen || !is_style_available)
        {
            matched = self.match_installed_fonts(&tt_normalize_name(&subst_name));
        }
        if matched.is_empty() && base_font.is_none() {
            if !is_cjk {
                if !check_support_third_part_font(&family, &mut pitch_family) {
                    is_italic = italic_angle != 0;
                    // When `skip_font_enumeration` is true (version 2),
                    // FontMapper relies on `map_font()` to handle font
                    // matching with the correct weight. Don't reset weight
                    // here as it would break bold/light font variants.
                    if !self.skip_font_enumeration {
                        weight = old_weight;
                    }
                }
                if is_narrow_font_name(&subst_name) {
                    family = ByteString::from(NARROW_FAMILY);
                }
            } else {
                subst_font.set_subst_cjk(true);
                if font_style != 0 {
                    subst_font.set_weight_cjk(weight);
                }
                if font_style_is_italic(font_style) {
                    subst_font.set_italic_cjk(true);
                }
            }
            if font_style_is_italic(flags) {
                is_italic = true;
            }
        } else {
            italic_angle = 0;
            if font_style == FONT_STYLE_NORMAL {
                weight = FONT_WEIGHT_NORMAL;
            }
            if !matched.is_empty() {
                family = matched.clone();
            }
            if let Some(font) = base_font {
                let font = adjust_base_font_for_style(font, font_style);
                base_font = Some(font);
                family = font.get_canonical_font_name();
            }
        }
        if let Some(font) =
            font_info.map_font(self, weight, is_italic, charset, pitch_family, &family)
        {
            return self.use_external_subst(
                &*font_info,
                font,
                &subst_name,
                weight,
                is_italic,
                italic_angle,
                charset,
                subst_font,
            );
        }

        if is_cjk {
            is_italic = italic_angle != 0;
            weight = old_weight;
        }
        if !matched.is_empty() {
            let Some(font) = font_info.get_font(&matched) else {
                return self.use_internal_subst(
                    base_font,
                    old_weight,
                    italic_angle,
                    pitch_family,
                    subst_font,
                );
            };
            return self.use_external_subst(
                &*font_info,
                font,
                &subst_name,
                weight,
                is_italic,
                italic_angle,
                charset,
                subst_font,
            );
        }

        if charset == Charset::Symbol {
            if subst_name == "Symbol" {
                subst_font.set_family("Chrome Symbol");
                subst_font.set_charset(Charset::Symbol);
                return self.use_internal_subst(
                    Some(StandardFont::Symbol),
                    old_weight,
                    italic_angle,
                    pitch_family,
                    subst_font,
                );
            }
            return self.find_subst_face(
                &family,
                is_truetype,
                flags & !FONT_STYLE_SYMBOLIC,
                weight,
                italic_angle,
                CodePage::DefAnsi,
                subst_font,
            );
        }

        let other_face = if charset == Charset::Ansi {
            None
        } else {
            self.face_array.iter().find(|face| face.charset == charset)
        };
        let Some(other_face) = other_face else {
            return self.use_internal_subst(
                base_font,
                old_weight,
                italic_angle,
                pitch_family,
                subst_font,
            );
        };
        let font = font_info.get_font(&other_face.name)?;
        self.use_external_subst(
            &*font_info,
            font,
            &subst_name,
            weight,
            is_italic,
            italic_angle,
            charset,
            subst_font,
        )
    }

    /// `GetFaceSize`
    pub fn get_face_size(&self) -> usize {
        self.face_array.len()
    }

    /// `GetFaceName`: `None` if `index` is not less than
    /// [`FontMapper::get_face_size`].
    pub fn get_face_name(&self, index: usize) -> Option<&ByteString> {
        self.face_array.get(index).map(|face| &face.name)
    }

    /// `HasInstalledFont`
    pub fn has_installed_font(&self, name: &[u8]) -> bool {
        self.installed_ttfonts.iter().any(|font| font == name)
    }

    /// `HasLocalizedFont`
    pub fn has_localized_font(&self, name: &[u8]) -> bool {
        self.localized_ttfonts.iter().any(|(font, _)| font == name)
    }

    /// `RawBytesForIndex`: the file of an installed font; empty if there is
    /// none.
    pub fn raw_bytes_for_index(&self, index: usize) -> Vec<u8> {
        let (Some(font_info), Some(name)) = (self.font_info.clone(), self.get_face_name(index))
        else {
            return Vec::new();
        };
        let Some(font) = font_info.map_font(self, 0, false, Charset::Default, 0, name) else {
            return Vec::new();
        };
        let _scoped_font = ScopedFontDeleter {
            font_info: &*font_info,
            font,
        };
        read_font_data(&*font_info, font, TABLE_NONE).unwrap_or_default()
    }

    /// `GetCachedTTCFace`
    fn get_cached_ttc_face(
        &mut self,
        font_info: &dyn SystemFontInfo,
        font: FontHandle,
        ttc_size: usize,
        data_size: usize,
    ) -> Option<Rc<Face>> {
        let font_offset = ttc_size.checked_sub(data_size)?;
        let font_data = read_font_data_of_size(font_info, font, TABLE_TTCF, ttc_size)?;

        let key = (ttc_size, get_checksum_from_tt(&font_data));
        let cache_entry = match self.ttc_face_map.get(&key).and_then(Weak::upgrade) {
            Some(cache_entry) => cache_entry,
            None => {
                let new_entry = FontCacheEntry::new(font_data);
                self.ttc_face_map.insert(key, Rc::downgrade(&new_entry));
                new_entry
            }
        };
        cache_entry.get_or_open_face(get_ttc_index(&cache_entry.data, font_offset))
    }

    /// `GetCachedFace`
    fn get_cached_face(
        &mut self,
        font_info: &dyn SystemFontInfo,
        font: FontHandle,
        subst_name: &ByteString,
        weight: i32,
        is_italic: bool,
        data_size: usize,
    ) -> Option<Rc<Face>> {
        let key = (subst_name.clone(), weight, is_italic);
        let cache_entry = match self.face_map.get(&key).and_then(Weak::upgrade) {
            Some(cache_entry) => cache_entry,
            None => {
                let font_data = read_font_data_of_size(font_info, font, TABLE_NONE, data_size)?;
                let new_entry = FontCacheEntry::new(font_data);
                self.face_map.insert(key, Rc::downgrade(&new_entry));
                new_entry
            }
        };
        cache_entry.get_or_open_face(0)
    }
}

/// `GetFontData`, twice: for the size of the table, and for the table.
fn read_font_data(font_info: &dyn SystemFontInfo, font: FontHandle, table: u32) -> Option<Vec<u8>> {
    let size = font_info.get_font_data(font, table, &mut []);
    if size == 0 {
        return None;
    }
    read_font_data_of_size(font_info, font, table, size)
}

fn read_font_data_of_size(
    font_info: &dyn SystemFontInfo,
    font: FontHandle,
    table: u32,
    size: usize,
) -> Option<Vec<u8>> {
    let mut buffer = vec![0u8; size];
    (font_info.get_font_data(font, table, &mut buffer) == size).then_some(buffer)
}

#[cfg(test)]
#[path = "font_mapper_tests.rs"]
mod tests;
