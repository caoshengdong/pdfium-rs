// Copyright 2018 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/fx_font.cpp, fx_font.h, fx_fontencoding.h

//! What the font modules share: style flags, weights, and readers for
//! single tables of TrueType and OpenType files.
//!
//! The platform and encoding numbers of `fx_font.h` are in the `face`
//! crate, and so are `FontEncoding` and `NormalizeFontMetric`; they are
//! re-exported here.

use fxcrt::extension::fxsys_is_upper_ascii;
use fxcrt::safe_types::CheckedNumeric;
use fxcrt::{ByteString, Point, Rect, widestring};

use crate::text_glyph_pos::TextGlyphPos;

pub use face::{CharCodeAndIndex, FontEncoding, normalize_font_metric};
use face::{MAC_ENCODING_ROMAN, PLATFORM_MAC, PLATFORM_WINDOWS, WINDOWS_ENCODING_UNICODE};

/// `kFontPitchFamilyFixed`
pub const FONT_PITCH_FAMILY_FIXED: u32 = 1 << 0;
/// `kFontPitchFamilyRoman`
pub const FONT_PITCH_FAMILY_ROMAN: u32 = 1 << 4;
/// `kFontPitchFamilyScript`
pub const FONT_PITCH_FAMILY_SCRIPT: u32 = 1 << 6;

// Defined in ISO 32000-1:2008 spec, table 123.
// Defined in ISO 32000-2:2020 spec, table 121.

/// `kFontStyleNormal`
pub const FONT_STYLE_NORMAL: u32 = 0;
/// `kFontStyleFixedPitch`
pub const FONT_STYLE_FIXED_PITCH: u32 = 1 << 0;
/// `kFontStyleSerif`
pub const FONT_STYLE_SERIF: u32 = 1 << 1;
/// `kFontStyleSymbolic`
pub const FONT_STYLE_SYMBOLIC: u32 = 1 << 2;
/// `kFontStyleScript`
pub const FONT_STYLE_SCRIPT: u32 = 1 << 3;
/// `kFontStyleNonSymbolic`
pub const FONT_STYLE_NON_SYMBOLIC: u32 = 1 << 5;
/// `kFontStyleItalic`
pub const FONT_STYLE_ITALIC: u32 = 1 << 6;
/// `kFontStyleAllCap`
pub const FONT_STYLE_ALL_CAP: u32 = 1 << 16;
/// `kFontStyleSmallCap`
pub const FONT_STYLE_SMALL_CAP: u32 = 1 << 17;
/// `kFontStyleForceBold`
pub const FONT_STYLE_FORCE_BOLD: u32 = 1 << 18;

// Font weight values that are in use.

/// `kFontWeightExtraLight`
pub const FONT_WEIGHT_EXTRA_LIGHT: i32 = 100;
/// `kFontWeightNormal`
pub const FONT_WEIGHT_NORMAL: i32 = 400;
/// `kFontWeightBold`
pub const FONT_WEIGHT_BOLD: i32 = 700;
/// `kFontWeightExtraBold`
pub const FONT_WEIGHT_EXTRA_BOLD: i32 = 900;

/// `kFontUseExternAttr`: indicates that font properties (style, weight, ...)
/// come from an external source rather than the font file itself.
pub const FONT_USE_EXTERN_ATTR: u32 = 0x80000;

/// `FontTableLocation`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontTableLocation {
    pub offset: u32,
    pub size: u32,
}

/// `FontAntiAliasingMode`
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FontAntiAliasingMode {
    /// `kNormal`: a byte of coverage for every pixel.
    Normal,
    /// `kMono`: pixels are fully covered or not at all.
    Mono,
    /// `kLcd`: a byte of coverage for every third of a pixel.
    Lcd,
}

/// `kSubsettedFontPrefixLength`: the length of the font subset prefix, as
/// defined in ISO 32000-1:2008 spec, section 9.6.4 "Font Subsets".
pub const SUBSETTED_FONT_PREFIX_LENGTH: usize = 6;

/// `CFX_FontMapper::MakeTag`: a table or feature tag as a number.
pub const fn make_tag(tag: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*tag)
}

/// `GetUInt16MSBFirst` of the two bytes at `offset`.
pub(crate) fn get_u16(data: &[u8], offset: usize) -> Option<u16> {
    let bytes = data.get(offset..)?.first_chunk::<2>()?;
    Some(u16::from_be_bytes(*bytes))
}

/// `GetUInt32MSBFirst` of the four bytes at `offset`.
pub(crate) fn get_u32(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..)?.first_chunk::<4>()?;
    Some(u32::from_be_bytes(*bytes))
}

fn get_string_from_table(string_span: &[u8], offset: u16, length: u16) -> &[u8] {
    let start = usize::from(offset);
    string_span
        .get(start..start + usize::from(length))
        .unwrap_or(&[])
}

/// `GetGlyphsBBox`: the box around the bitmaps of `glyphs`.
pub fn get_glyphs_bbox(glyphs: &[TextGlyphPos], anti_alias_is_lcd: bool) -> Rect {
    let mut rect: Option<Rect> = None;
    for glyph in glyphs {
        let Some(glyph_bitmap) = &glyph.glyph else {
            continue;
        };
        let Some(point) = glyph.get_origin(Point { x: 0, y: 0 }) else {
            continue;
        };

        let mut char_width = glyph_bitmap.get_bitmap().width();
        if anti_alias_is_lcd {
            char_width /= 3;
        }

        let char_right = CheckedNumeric::<i32>::from_value(point.x) + char_width;
        let Some(char_right) = char_right.value() else {
            continue;
        };

        let char_bottom =
            CheckedNumeric::<i32>::from_value(point.y) + glyph_bitmap.get_bitmap().height();
        let Some(char_bottom) = char_bottom.value() else {
            continue;
        };

        rect = Some(match rect {
            Some(rect) => Rect {
                left: rect.left.min(point.x),
                top: rect.top.min(point.y),
                right: rect.right.max(char_right),
                bottom: rect.bottom.max(char_bottom),
            },
            None => Rect {
                left: point.x,
                top: point.y,
                right: char_right,
                bottom: char_bottom,
            },
        });
    }
    rect.unwrap_or_default()
}

/// `GetNameFromTT`: the string with the number `name_id` in a 'name' table,
/// from a Macintosh Roman or a Windows Unicode record.
pub fn get_name_from_tt(name_table: &[u8], name_id: u32) -> ByteString {
    find_name_in_tt(name_table, name_id).unwrap_or_default()
}

fn find_name_in_tt(name_table: &[u8], name_id: u32) -> Option<ByteString> {
    let name_count = usize::from(get_u16(name_table, 2)?);
    let string_offset = usize::from(get_u16(name_table, 4)?);
    // We will ignore the possibility of overlap of structures and
    // string table as if it's all corrupt there's not a lot we can do.
    let string_span = name_table.get(string_offset..)?;
    let records = name_table.get(6..)?.get(..name_count * 12)?;
    for record in records.as_chunks::<12>().0 {
        let field = |index: usize| u16::from_be_bytes([record[index * 2], record[index * 2 + 1]]);
        if u32::from(field(3)) != name_id {
            continue;
        }
        let platform_identifier = field(0);
        let platform_encoding = field(1);
        let string = get_string_from_table(string_span, field(5), field(4));
        if platform_identifier == PLATFORM_MAC && platform_encoding == MAC_ENCODING_ROMAN {
            return Some(ByteString::from(string));
        }
        if platform_identifier == PLATFORM_WINDOWS && platform_encoding == WINDOWS_ENCODING_UNICODE
        {
            // This name is always UTF16-BE and we have to convert it to UTF8.
            if string.is_empty() || !string.len().is_multiple_of(2) {
                return None;
            }
            return Some(widestring::to_utf8(&widestring::from_utf16be(string)));
        }
    }
    None
}

/// `GetTTCIndex`: the number of the face whose table directory is at
/// `font_offset` in a collection, and 0 if there is none.
pub fn get_ttc_index(font_data: &[u8], font_offset: usize) -> u32 {
    let face_count = get_u32(font_data, 8).unwrap_or(0);
    // The original ends the process at an offset beyond the file.
    let offsets = font_data.get(12..).unwrap_or(&[]);
    for (face_index, offset) in (0..face_count).zip(offsets.as_chunks::<4>().0) {
        if get_u32(offset, 0).map(|offset| offset as usize) == Some(font_offset) {
            return face_index;
        }
    }
    0
}

/// `FindFontTableLocation`: looks `tag` up in the records of a table
/// directory.
pub fn find_font_table_location(table_dir: &[u8], tag: u32) -> Option<FontTableLocation> {
    table_dir
        .as_chunks::<16>()
        .0
        .iter()
        .find(|entry| get_u32(&entry[..], 0) == Some(tag))
        .and_then(|entry| {
            Some(FontTableLocation {
                offset: get_u32(entry, 8)?,
                size: get_u32(entry, 12)?,
            })
        })
}

/// `GetCodePageRangeFromOS2`: ulCodePageRange1 of an 'OS/2' table.
pub fn get_code_page_range_from_os2(os2_table: &[u8]) -> u32 {
    if os2_table.len() < 86 {
        return 0;
    }
    get_u32(os2_table, 78).unwrap_or(0)
}

/// `GetGlyphCountFromMaxp`
pub fn get_glyph_count_from_maxp(maxp_table: &[u8]) -> u16 {
    get_u16(maxp_table, 4).unwrap_or(0)
}

/// `FontStyleIsForceBold`
pub const fn font_style_is_force_bold(style: u32) -> bool {
    style & FONT_STYLE_FORCE_BOLD != 0
}

/// `FontStyleIsItalic`
pub const fn font_style_is_italic(style: u32) -> bool {
    style & FONT_STYLE_ITALIC != 0
}

/// `FontStyleIsFixedPitch`
pub const fn font_style_is_fixed_pitch(style: u32) -> bool {
    style & FONT_STYLE_FIXED_PITCH != 0
}

/// `FontStyleIsSymbolic`
pub const fn font_style_is_symbolic(style: u32) -> bool {
    style & FONT_STYLE_SYMBOLIC != 0
}

/// `FontStyleIsNonSymbolic`
pub const fn font_style_is_non_symbolic(style: u32) -> bool {
    style & FONT_STYLE_NON_SYMBOLIC != 0
}

/// `FontStyleIsAllCaps`
pub const fn font_style_is_all_caps(style: u32) -> bool {
    style & FONT_STYLE_ALL_CAP != 0
}

/// `FontStyleIsSerif`
pub const fn font_style_is_serif(style: u32) -> bool {
    style & FONT_STYLE_SERIF != 0
}

/// `FontStyleIsScript`
pub const fn font_style_is_script(style: u32) -> bool {
    style & FONT_STYLE_SCRIPT != 0
}

/// `FontFamilyIsFixedPitch`
pub const fn font_family_is_fixed_pitch(family: u32) -> bool {
    family & FONT_PITCH_FAMILY_FIXED != 0
}

/// `FontFamilyIsRoman`
pub const fn font_family_is_roman(family: u32) -> bool {
    family & FONT_PITCH_FAMILY_ROMAN != 0
}

/// `FontFamilyIsScript`
pub const fn font_family_is_script(family: u32) -> bool {
    family & FONT_PITCH_FAMILY_SCRIPT != 0
}

/// `UnicodeFromAdobeName`: 0 if `name` is not a known glyph name.
pub fn unicode_from_adobe_name(name: &[u8]) -> u32 {
    // The original stops at the end of the C string.
    let name = name.split(|&b| b == 0).next().unwrap_or(&[]);
    fontdata::fxft_unicode_from_adobe_name(name) & 0x7FFF_FFFF
}

/// `AdobeNameFromUnicode`: empty if the character has no glyph name.
pub fn adobe_name_from_unicode(unicode: u32) -> ByteString {
    ByteString::from(fontdata::fxft_adobe_name_from_unicode(unicode))
}

/// `MaybeRemoveSubsettedFontPrefix`: removes the "XXXXXX+" prefix from a
/// subsetted font name if present. The prefix must be 6 uppercase ASCII
/// letters followed by a '+'.
pub fn maybe_remove_subsetted_font_prefix(font_name: &mut ByteString) {
    let name = font_name.as_bytes();
    if name.len() > SUBSETTED_FONT_PREFIX_LENGTH
        && name[SUBSETTED_FONT_PREFIX_LENGTH] == b'+'
        && name[..SUBSETTED_FONT_PREFIX_LENGTH]
            .iter()
            .all(|&ch| fxsys_is_upper_ascii(ch))
    {
        *font_name = font_name.substr_from(SUBSETTED_FONT_PREFIX_LENGTH + 1);
    }
}

/// `IsOpenTypeCFF`: whether the font data starts with the "OTTO" tag,
/// indicating an OpenType font with CFF data.
pub fn is_open_type_cff(data: &[u8]) -> bool {
    data.starts_with(b"OTTO")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_from_adobe_name_test() {
        assert_eq!(0x0000, unicode_from_adobe_name(b"nonesuch"));
        assert_eq!(0x0000, unicode_from_adobe_name(b""));
        assert_eq!(0x00b6, unicode_from_adobe_name(b"paragraph"));
        assert_eq!(0x00d3, unicode_from_adobe_name(b"Oacute"));
        assert_eq!(0x00fe, unicode_from_adobe_name(b"thorn"));
        assert_eq!(0x0384, unicode_from_adobe_name(b"tonos"));
        assert_eq!(0x2022, unicode_from_adobe_name(b"bullet"));
    }

    #[test]
    fn adobe_name_from_unicode_test() {
        assert_eq!("", adobe_name_from_unicode(0x0000));
        assert_eq!("divide", adobe_name_from_unicode(0x00f7));
        assert_eq!("Lslash", adobe_name_from_unicode(0x0141));
        assert_eq!("tonos", adobe_name_from_unicode(0x0384));
        assert_eq!("afii57513", adobe_name_from_unicode(0x0691));
        assert_eq!("angkhankhuthai", adobe_name_from_unicode(0x0e5a));
        assert_eq!("Euro", adobe_name_from_unicode(0x20ac));
    }

    #[test]
    fn find_font_table_location_test() {
        #[rustfmt::skip]
        let table_dir: [u8; 32] = [
            // Table Directory Entry 1 ('head')
            b'h', b'e', b'a', b'd', 0x00, 0x00, 0x00, 0x00,  // checksum
            0x00, 0x00, 0x00, 0x2C,                          // offset = 44
            0x00, 0x00, 0x00, 0x0A,                          // length = 10

            // Table Directory Entry 2 ('name')
            b'n', b'a', b'm', b'e', 0x00, 0x00, 0x00, 0x00,  // checksum
            0x00, 0x00, 0x00, 0x36,                          // offset = 54
            0x00, 0x00, 0x00, 0x14,                          // length = 20
        ];
        let head = Some(FontTableLocation {
            offset: 44,
            size: 10,
        });
        let name = Some(FontTableLocation {
            offset: 54,
            size: 20,
        });

        assert_eq!(
            head,
            find_font_table_location(&table_dir, make_tag(b"head"))
        );
        assert_eq!(
            name,
            find_font_table_location(&table_dir, make_tag(b"name"))
        );
        // 'gasp' tag (not found)
        assert_eq!(
            None,
            find_font_table_location(&table_dir, make_tag(b"gasp"))
        );

        // Truncated table directory
        let truncated = &table_dir[..20];
        assert_eq!(head, find_font_table_location(truncated, make_tag(b"head")));
        assert_eq!(None, find_font_table_location(truncated, make_tag(b"name")));

        // Too short for one entry (less than 16 bytes)
        assert_eq!(
            None,
            find_font_table_location(&table_dir[..10], make_tag(b"head"))
        );
    }

    #[test]
    fn get_code_page_range_from_os2_test() {
        // OS/2 table version 1+ must be at least 86 bytes to contain codepage
        // ranges
        assert_eq!(0, get_code_page_range_from_os2(&[0; 85]));

        let mut mock_os2 = [0u8; 86];
        // ulCodePageRange1 is at offset 78 (4 bytes)
        mock_os2[78..82].copy_from_slice(&[0x12, 0x34, 0x56, 0x78]);
        assert_eq!(0x12345678, get_code_page_range_from_os2(&mock_os2));
    }

    #[test]
    fn get_glyph_count_from_maxp_test() {
        // maxp table must be at least 6 bytes to contain glyph count
        assert_eq!(0, get_glyph_count_from_maxp(&[0; 5]));

        // numGlyphs is at offset 4 (2 bytes)
        assert_eq!(0x1234, get_glyph_count_from_maxp(&[0, 0, 0, 0, 0x12, 0x34]));
    }

    #[test]
    fn subsetted_font_prefix() {
        let strip = |name: &str| {
            let mut name = ByteString::from(name);
            maybe_remove_subsetted_font_prefix(&mut name);
            name
        };
        assert_eq!("Arial", strip("ABCDEF+Arial"));
        assert_eq!("ABCDEf+Arial", strip("ABCDEf+Arial"));
        assert_eq!("ABCDE+Arial", strip("ABCDE+Arial"));
        assert_eq!("ABCDEF", strip("ABCDEF"));
        assert_eq!("", strip("ABCDEF+"));
    }

    #[test]
    fn ttc_index_of_damaged_collections() {
        assert_eq!(0, get_ttc_index(b"", 12));
        assert_eq!(0, get_ttc_index(b"ttcf\0\x01\0\0\xff\xff\xff\xff\0\0", 12));
        let ttc = b"ttcf\0\x01\0\0\0\0\0\x02\0\0\0\x20\0\0\0\x40";
        assert_eq!(1, get_ttc_index(ttc, 0x40));
        assert_eq!(0, get_ttc_index(ttc, 0x41));
    }
}
