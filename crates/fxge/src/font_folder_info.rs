// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/cfx_folderfontinfo.cpp, cfx_folderfontinfo.h, linux/fx_linux_impl.cpp, apple/capple_platform.cpp

//! The fonts in folders of the computer.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use fxcrt::ByteString;
use fxcrt::codepage::{Charset, charset_flag_for_charset};
use fxcrt::extension::fxsys_is_lower_ascii;

use crate::font_mapper::FontMapper;
use crate::font_system_info::{FontHandle, SystemFontInfo, TABLE_NONE, TABLE_TTCF};
use crate::font_util::{
    FONT_STYLE_FORCE_BOLD, FONT_STYLE_ITALIC, FONT_STYLE_SERIF, FontTableLocation,
    find_font_table_location, font_family_is_fixed_pitch, font_family_is_roman,
    font_family_is_script, font_style_is_fixed_pitch, font_style_is_force_bold,
    font_style_is_italic, font_style_is_script, font_style_is_serif, get_code_page_range_from_os2,
    get_name_from_tt, get_u16, get_u32, make_tag,
};

/// `kBase14Substs`: what the standard fonts are called in most systems.
const BASE14_SUBSTS: [(&str, &str); 12] = [
    ("Courier", "Courier New"),
    ("Courier-Bold", "Courier New Bold"),
    ("Courier-BoldOblique", "Courier New Bold Italic"),
    ("Courier-Oblique", "Courier New Italic"),
    ("Helvetica", "Arial"),
    ("Helvetica-Bold", "Arial Bold"),
    ("Helvetica-BoldOblique", "Arial Bold Italic"),
    ("Helvetica-Oblique", "Arial Italic"),
    ("Times-Roman", "Times New Roman"),
    ("Times-Bold", "Times New Roman Bold"),
    ("Times-BoldItalic", "Times New Roman Bold Italic"),
    ("Times-Italic", "Times New Roman Italic"),
];

/// The bits of ulCodePageRange1 of the 'OS/2' table and the character sets
/// they stand for, in the order `ReportFace` looks at them.
const CODE_PAGE_BITS: [(u32, Charset); 16] = [
    (1, Charset::MsWinEasternEuropean),
    (2, Charset::MsWinCyrillic),
    (3, Charset::MsWinGreek),
    (4, Charset::MsWinTurkish),
    (5, Charset::MsWinHebrew),
    (6, Charset::MsWinArabic),
    (7, Charset::MsWinBaltic),
    (8, Charset::MsWinVietnamese),
    (16, Charset::Thai),
    (17, Charset::ShiftJis),
    (18, Charset::ChineseSimplified),
    (19, Charset::Hangul),
    (20, Charset::ChineseTraditional),
    (21, Charset::Johab),
    (30, Charset::Oem),
    (31, Charset::Symbol),
];

/// The order in which `GetFontCharset` looks at the character sets of a
/// font: in order of specificity (Symbol and CJK first, then regional, then
/// ANSI last) to ensure resolving kDefault to the most specific charset
/// supported by the font (e.g. preventing CJK fonts that also support ANSI
/// from being incorrectly resolved as ANSI).
const CHARSETS_BY_SPECIFICITY: [Charset; 17] = [
    Charset::Symbol,
    Charset::ShiftJis,
    Charset::ChineseSimplified,
    Charset::ChineseTraditional,
    Charset::Hangul,
    Charset::Johab,
    Charset::MsWinCyrillic,
    Charset::MsWinGreek,
    Charset::MsWinTurkish,
    Charset::MsWinHebrew,
    Charset::MsWinArabic,
    Charset::MsWinBaltic,
    Charset::MsWinVietnamese,
    Charset::Thai,
    Charset::MsWinEasternEuropean,
    Charset::Oem,
    Charset::Ansi,
];

/// Folders within folders are read this deep. The original has no limit, so
/// it follows links that lead back until the path is too long.
const MAX_FOLDER_DEPTH: usize = 32;

/// `DataVectorAtLocation`
fn data_at_location(file: &mut File, filesize: u64, loc: FontTableLocation) -> Option<Vec<u8>> {
    if u64::from(loc.offset) + u64::from(loc.size) > filesize {
        return None;
    }
    read_at(file, u64::from(loc.offset), loc.size as usize)
}

/// `size` bytes from `offset`; `None` if the file is shorter.
fn read_at(file: &mut File, offset: u64, size: usize) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut data = Vec::new();
    file.take(size as u64).read_to_end(&mut data).ok()?;
    (data.len() == size).then_some(data)
}

/// `CFX_FolderFontInfo::FontFaceInfo`
#[derive(Debug)]
struct FontFaceInfo {
    file_path: PathBuf,
    face_name: ByteString,
    font_tables: Vec<u8>,
    font_offset: u32,
    file_size: u32,
    styles: u32,
    /// `Mask<FX_CharsetFlag>`
    charsets: u32,
}

impl FontFaceInfo {
    const SIMILARITY_SCORE_MAX: i32 = 68;

    fn has_charset(&self, charset: Charset) -> bool {
        self.charsets & charset_flag(charset) != 0
    }

    /// `IsEligibleForFindFont`
    fn is_eligible_for_find_font(&self, charset: Charset) -> bool {
        self.has_charset(charset) || charset == Charset::Default
    }

    /// `SimilarityScore`
    fn similarity_score(
        &self,
        weight: i32,
        is_italic: bool,
        pitch_family: u32,
        exact_match_bonus: bool,
    ) -> i32 {
        let mut score = 0;
        if font_style_is_force_bold(self.styles) == (weight > 400) {
            score += 16;
        }
        if font_style_is_italic(self.styles) == is_italic {
            score += 16;
        }
        if font_style_is_serif(self.styles) == font_family_is_roman(pitch_family) {
            score += 16;
        }
        if font_style_is_script(self.styles) == font_family_is_script(pitch_family) {
            score += 8;
        }
        if font_style_is_fixed_pitch(self.styles) == font_family_is_fixed_pitch(pitch_family) {
            score += 8;
        }
        if exact_match_bonus {
            score += 4;
        }
        score
    }
}

fn charset_flag(charset: Charset) -> u32 {
    charset_flag_for_charset(charset) as u32
}

/// The fonts found so far, each of which keeps its place in `faces`.
#[derive(Debug, Default)]
struct FontList {
    faces: Vec<FontFaceInfo>,
    by_name: BTreeMap<ByteString, usize>,
}

impl FontList {
    fn find(&self, name: &[u8]) -> Option<FontHandle> {
        self.by_name.get(name).copied().map(FontHandle)
    }

    fn insert(&mut self, info: FontFaceInfo) {
        let index = self.faces.len();
        self.by_name.insert(info.face_name.clone(), index);
        self.faces.push(info);
    }

    fn get(&self, font: FontHandle) -> Option<&FontFaceInfo> {
        self.faces.get(font.0)
    }
}

/// How `MapFont` picks a font for one that is not installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontMapping {
    /// `CFX_FolderFontInfo`: not at all.
    None,
    /// `CFX_LinuxFontInfo`
    Linux,
    /// `CFX_MacFontInfo`
    Mac,
}

/// `CFX_FolderFontInfo`, `CFX_LinuxFontInfo` and `CFX_MacFontInfo`: the
/// .ttf, .ttc and .otf files in a list of folders and the folders in them.
#[derive(Debug)]
pub struct FolderFontInfo {
    mapping: FontMapping,
    path_list: Vec<PathBuf>,
    font_list: RefCell<FontList>,
}

impl FolderFontInfo {
    /// `CFX_FolderFontInfo()`: without any folder.
    pub fn new(mapping: FontMapping) -> Self {
        Self {
            mapping,
            path_list: Vec::new(),
            font_list: RefCell::default(),
        }
    }

    /// `CreateDefaultSystemFontInfo`: with the folders `user_paths`, or, if
    /// that is `None`, those that `mapping` stands for.
    pub fn with_paths(mapping: FontMapping, user_paths: Option<&[PathBuf]>) -> Self {
        let mut info = Self::new(mapping);
        if let Some(user_paths) = user_paths {
            for path in user_paths {
                info.add_path(path);
            }
            return info;
        }
        for path in Self::default_paths(mapping) {
            info.add_path(path);
        }
        info
    }

    /// The folders PDFium looks into on a system. It does not know the "~"
    /// of the first one for macOS, so that one is never found.
    pub fn default_paths(mapping: FontMapping) -> &'static [&'static str] {
        match mapping {
            FontMapping::None => &[],
            FontMapping::Linux => &[
                "/usr/share/fonts",
                "/usr/share/X11/fonts/Type1",
                "/usr/share/X11/fonts/TTF",
                "/usr/local/share/fonts",
            ],
            FontMapping::Mac => &["~/Library/Fonts", "/Library/Fonts", "/System/Library/Fonts"],
        }
    }

    /// `AddPath`
    pub fn add_path(&mut self, path: impl Into<PathBuf>) {
        self.path_list.push(path.into());
    }

    /// `FindFamilyNameMatch`
    pub fn find_family_name_match(family_name: &[u8], installed_font_name: &ByteString) -> bool {
        let Some(result) = installed_font_name.find(family_name) else {
            return false;
        };

        // Rule out the case that `family_name` is a substring of
        // `installed_font_name` but their family names are actually different
        // words. For example: "Univers" and "Universal" are not a match
        // because they have different family names, but "Univers" and
        // "Univers Bold" are a match.
        !installed_font_name
            .as_bytes()
            .get(result + family_name.len())
            .is_some_and(|&ch| fxsys_is_lower_ascii(ch))
    }

    /// `ScanPath`
    fn scan_path(&self, mapper: &mut FontMapper, path: &Path, depth: usize) {
        let Ok(entries) = std::fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            let full_path = entry.path();
            let Ok(metadata) = std::fs::metadata(&full_path) else {
                continue;
            };
            if metadata.is_dir() {
                if depth < MAX_FOLDER_DEPTH {
                    self.scan_path(mapper, &full_path, depth + 1);
                }
                continue;
            }
            let extension = full_path
                .extension()
                .map(|extension| extension.to_ascii_lowercase());
            // Pipes and devices are not opened, which could wait for ever.
            if metadata.is_file()
                && extension.is_some_and(|e| e == "ttf" || e == "ttc" || e == "otf")
            {
                self.scan_file(mapper, &full_path);
            }
        }
    }

    /// `ScanFile`. `None` if it ends early.
    fn scan_file(&self, mapper: &mut FontMapper, path: &Path) -> Option<()> {
        let mut file = File::open(path).ok()?;
        let filesize = file.metadata().ok()?.len();

        let buffer = read_at(&mut file, 0, 12)?;
        if get_u32(&buffer, 0)? != TABLE_TTCF {
            return self.report_face(mapper, path, &mut file, filesize, 0);
        }

        let faces = u64::from(get_u32(&buffer, 8)?);
        if faces * 4 > filesize {
            return None;
        }
        let offsets = read_at(&mut file, 12, faces as usize * 4)?;
        for offset in offsets.as_chunks::<4>().0 {
            self.report_face(mapper, path, &mut file, filesize, get_u32(offset, 0)?);
        }
        Some(())
    }

    /// `ReportFace`: reads what there is to know about a face, and tells the
    /// mapper about it. `None` if it is not one.
    fn report_face(
        &self,
        mapper: &mut FontMapper,
        path: &Path,
        file: &mut File,
        filesize: u64,
        offset: u32,
    ) -> Option<()> {
        let buffer = read_at(file, u64::from(offset), 12)?;
        let table_count = usize::from(get_u16(&buffer, 4)?);
        let tables = read_at(file, u64::from(offset) + 12, table_count * 16)?;
        let mut read_table = |tag: &[u8; 4]| {
            let loc = find_font_table_location(&tables, make_tag(tag))?;
            data_at_location(file, filesize, loc)
        };

        let names_data = read_table(b"name")?;
        let mut facename = get_name_from_tt(&names_data, 1);
        if facename.is_empty() {
            return None;
        }

        let style = get_name_from_tt(&names_data, 2);
        if style != "Regular" {
            facename += " ";
            facename += &style;
        }

        if self.font_list.borrow().find(&facename).is_some() {
            return None;
        }

        let mut charsets = 0;
        // This corresponds to OS/2 table ulCodePageRange1.
        // See https://learn.microsoft.com/en-us/typography/opentype/spec/os2
        let codepages = read_table(b"OS/2").map_or(0, |data| get_code_page_range_from_os2(&data));
        for (bit, charset) in CODE_PAGE_BITS {
            if codepages & (1 << bit) != 0 {
                mapper.add_installed_font(&facename, charset);
                charsets |= charset_flag(charset);
            }
        }
        mapper.add_installed_font(&facename, Charset::Ansi);
        charsets |= charset_flag(Charset::Ansi);

        let mut styles = 0;
        if style.contains("Bold") {
            styles |= FONT_STYLE_FORCE_BOLD;
        }
        if style.contains("Italic") || style.contains("Oblique") {
            styles |= FONT_STYLE_ITALIC;
        }
        if facename.contains("Serif") {
            styles |= FONT_STYLE_SERIF;
        }

        self.font_list.borrow_mut().insert(FontFaceInfo {
            file_path: path.to_owned(),
            face_name: facename,
            font_tables: tables,
            font_offset: offset,
            file_size: filesize as u32,
            styles,
            charsets,
        });
        Some(())
    }

    /// `GetSubstFont`
    fn get_subst_font(&self, face: &ByteString) -> Option<FontHandle> {
        let (_, subst_name) = BASE14_SUBSTS.iter().find(|(name, _)| face == name)?;
        self.find(subst_name)
    }

    fn find(&self, name: &str) -> Option<FontHandle> {
        self.font_list.borrow().find(name.as_bytes())
    }

    /// `FindFont`
    fn find_font(
        &self,
        weight: i32,
        is_italic: bool,
        charset: Charset,
        pitch_family: u32,
        family: &ByteString,
        must_match_name: bool,
    ) -> Option<FontHandle> {
        let font_list = self.font_list.borrow();
        let mut best = None;
        let mut best_score = 0;
        if must_match_name {
            // Try a direct lookup for either a perfect score or to determine
            // a baseline similarity score.
            let direct = font_list.find(family);
            if let Some(font) = direct.and_then(|handle| font_list.get(handle))
                && font.is_eligible_for_find_font(charset)
            {
                best_score =
                    font.similarity_score(weight, is_italic, pitch_family, must_match_name);
                best = direct;
                if best_score == FontFaceInfo::SIMILARITY_SCORE_MAX {
                    return best;
                }
            }
        }

        for &index in font_list.by_name.values() {
            let handle = FontHandle(index);
            let Some(font) = font_list.get(handle) else {
                continue;
            };
            if !font.is_eligible_for_find_font(charset) {
                continue;
            }
            let score = font.similarity_score(
                weight,
                is_italic,
                pitch_family,
                must_match_name && family.get_length() == font.face_name.get_length(),
            );
            // `IsBetterMatch`: avoid the relatively expensive
            // find_family_name_match() unless there might be a better match.
            if score > best_score
                && (!must_match_name || Self::find_family_name_match(family, &font.face_name))
            {
                best_score = score;
                best = Some(handle);
            }
        }

        if best.is_none() && charset == Charset::Ansi && font_family_is_fixed_pitch(pitch_family) {
            return font_list.find(b"Courier New");
        }
        best
    }

    /// `CFX_LinuxFontInfo::MapFont`
    fn map_font_linux(
        &self,
        weight: i32,
        is_italic: bool,
        charset: Charset,
        pitch_family: u32,
        face: &ByteString,
    ) -> Option<FontHandle> {
        if let Some(font) = self.get_subst_font(face) {
            return Some(font);
        }

        let names: Option<&[&str]> = match charset {
            Charset::ShiftJis => Some(linux::get_japanese_fonts(face, weight, pitch_family)),
            Charset::ChineseSimplified => Some(&linux::GB_FONT_LIST),
            Charset::ChineseTraditional => Some(&linux::B5_FONT_LIST),
            Charset::Hangul => Some(&linux::HG_FONT_LIST),
            _ => None,
        };
        let is_cjk = names.is_some();
        names
            .unwrap_or_default()
            .iter()
            .find_map(|name| self.find(name))
            .or_else(|| self.find_font(weight, is_italic, charset, pitch_family, face, !is_cjk))
    }

    /// `CFX_MacFontInfo::MapFont`
    fn map_font_mac(
        &self,
        weight: i32,
        is_italic: bool,
        charset: Charset,
        pitch_family: u32,
        face: &ByteString,
    ) -> Option<FontHandle> {
        if let Some((_, subst_name)) = BASE14_SUBSTS.iter().find(|(name, _)| face == name) {
            return self.find(subst_name);
        }

        // The request may not ask for the bold and/or italic version of a
        // font by name. So try to construct the appropriate name. This is not
        // 100% foolproof as there are fonts that have "Oblique" or
        // "BoldOblique" or "Heavy" in their names instead. But this at least
        // works for common fonts like Arial and Times New Roman. A more
        // sophisticated approach would be to find all the fonts in the list
        // with `face` in the name, and examine the fonts to see which best
        // matches the requested characteristics.
        if !face.contains("Bold") && !face.contains("Italic") {
            let mut new_face = face.clone();
            if weight > 400 {
                new_face += " Bold";
            }
            if is_italic {
                new_face += " Italic";
            }
            let font = self.font_list.borrow().find(&new_face);
            if font.is_some() {
                return font;
            }
        }

        let font = self.font_list.borrow().find(face);
        if font.is_some() {
            return font;
        }

        if charset == Charset::Ansi && font_family_is_fixed_pitch(pitch_family) {
            return self.find("Courier New");
        }

        match charset {
            Charset::Ansi | Charset::Symbol => None,
            Charset::ShiftJis => {
                // `GetJapanesePreference`
                let is_mincho = !face.contains("Gothic")
                    && (font_family_is_roman(pitch_family) || weight <= 400);
                self.find(if is_mincho {
                    "Hiragino Mincho Pro W6"
                } else {
                    "Hiragino Kaku Gothic Pro W6"
                })
            }
            Charset::ChineseSimplified => self.find("STSong"),
            Charset::Hangul => self.find("AppleMyungjo"),
            Charset::ChineseTraditional => self.find("LiSong Pro Light"),
            // It has been looked for.
            _ => None,
        }
    }
}

impl SystemFontInfo for FolderFontInfo {
    fn enum_font_list(&self, mapper: &mut FontMapper) {
        for path in &self.path_list {
            self.scan_path(mapper, path, 0);
        }
    }

    fn map_font(
        &self,
        _mapper: &FontMapper,
        weight: i32,
        is_italic: bool,
        charset: Charset,
        pitch_family: u32,
        face: &ByteString,
    ) -> Option<FontHandle> {
        match self.mapping {
            FontMapping::None => None,
            FontMapping::Linux => {
                self.map_font_linux(weight, is_italic, charset, pitch_family, face)
            }
            FontMapping::Mac => self.map_font_mac(weight, is_italic, charset, pitch_family, face),
        }
    }

    fn get_font(&self, face: &ByteString) -> Option<FontHandle> {
        self.font_list.borrow().find(face)
    }

    fn get_font_data(&self, font: FontHandle, table: u32, buffer: &mut [u8]) -> usize {
        let font_list = self.font_list.borrow();
        let Some(font) = font_list.get(font) else {
            return 0;
        };
        let whole_file = FontTableLocation {
            offset: 0,
            size: font.file_size,
        };
        let loc = match table {
            TABLE_NONE => (font.font_offset == 0).then_some(whole_file),
            TABLE_TTCF => (font.font_offset != 0).then_some(whole_file),
            _ => find_font_table_location(&font.font_tables, table),
        };
        let Some(loc) = loc else {
            return 0;
        };
        let size = loc.size as usize;
        if size == 0 || buffer.len() < size {
            return size;
        }

        let data = File::open(&font.file_path)
            .ok()
            .and_then(|mut file| read_at(&mut file, u64::from(loc.offset), size));
        let Some(data) = data else {
            return 0;
        };
        buffer[..size].copy_from_slice(&data);
        size
    }

    fn get_face_name(&self, font: FontHandle) -> Option<ByteString> {
        let font_list = self.font_list.borrow();
        Some(font_list.get(font)?.face_name.clone())
    }

    fn get_font_charset(&self, font: FontHandle) -> Option<Charset> {
        let font_list = self.font_list.borrow();
        let font = font_list.get(font)?;
        CHARSETS_BY_SPECIFICITY
            .into_iter()
            .find(|&charset| font.has_charset(charset))
    }

    fn delete_font(&self, _font: FontHandle) {}
}

/// core/fxge/linux/fx_linux_impl.cpp
mod linux {
    use super::{ByteString, font_family_is_roman};

    /// `kJpFontTable`, in the order PGothic, Gothic, PMincho, Mincho.
    const JP_FONT_TABLE: [[&str; 5]; 4] = [
        [
            "MS PGothic",
            "TakaoPGothic",
            "VL PGothic",
            "IPAPGothic",
            "VL Gothic",
        ],
        [
            "MS Gothic",
            "TakaoGothic",
            "VL Gothic",
            "IPAGothic",
            "Kochi Gothic",
        ],
        [
            "MS PMincho",
            "TakaoPMincho",
            "IPAPMincho",
            "VL Gothic",
            "Kochi Mincho",
        ],
        [
            "MS Mincho",
            "TakaoMincho",
            "IPAMincho",
            "VL Gothic",
            "Kochi Mincho",
        ],
    ];

    pub const GB_FONT_LIST: [&str; 3] = [
        "AR PL UMing CN Light",
        "WenQuanYi Micro Hei",
        "AR PL UKai CN",
    ];

    pub const B5_FONT_LIST: [&str; 3] = [
        "AR PL UMing TW Light",
        "WenQuanYi Micro Hei",
        "AR PL UKai TW",
    ];

    pub const HG_FONT_LIST: [&str; 1] = ["UnDotum"];

    /// `GetJapanesePreference`, with the row of the table.
    pub fn get_japanese_fonts(
        face: &ByteString,
        weight: i32,
        pitch_family: u32,
    ) -> &'static [&'static str] {
        let contains = |name: &[u8]| face.contains(name);
        // The names are also looked for in Shift JIS.
        let index = if contains(b"Gothic") || contains(b"\x83\x53\x83\x56\x83\x62\x83\x4e") {
            let is_proportional =
                contains(b"PGothic") || contains(b"\x82\x6f\x83\x53\x83\x56\x83\x62\x83\x4e");
            if is_proportional { 0 } else { 1 }
        } else if contains(b"Mincho") || contains(b"\x96\xbe\x92\xa9") {
            let is_proportional = contains(b"PMincho") || contains(b"\x82\x6f\x96\xbe\x92\xa9");
            if is_proportional { 2 } else { 3 }
        } else if !font_family_is_roman(pitch_family) && weight > 400 {
            0
        } else {
            2
        };
        &JP_FONT_TABLE[index]
    }
}

#[cfg(test)]
#[path = "font_folder_info_tests.rs"]
mod tests;
