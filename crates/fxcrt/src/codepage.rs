// Copyright 2018 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/fx_codepage.cpp, fx_codepage.h

//! Windows code pages and GDI character sets, and the conversions between
//! bytes and characters as PDFium does them outside Windows.
//!
//! The tables of characters are in `codepage_data.rs`, which
//! `tools/gen_unicode.py` writes.

use crate::codepage_data::{
    MSDOS_THAI_UNICODES, MSWIN_ARABIC_UNICODES, MSWIN_BALTIC_UNICODES, MSWIN_CYRILLIC_UNICODES,
    MSWIN_EASTERN_EUROPEAN_UNICODES, MSWIN_GREEK_UNICODES, MSWIN_HEBREW_UNICODES,
    MSWIN_TURKISH_UNICODES,
};

/// Defines an enumeration with the numbers of the original, the list of its
/// enumerators, and the way back from a number, which in C++ is a cast.
macro_rules! numbered_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident: $repr:ident {
            $($(#[$variant_meta:meta])* $variant:ident = $value:literal,)*
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr($repr)]
        pub enum $name {
            $($(#[$variant_meta])* $variant = $value,)*
        }

        impl $name {
            /// Every enumerator, in the order of the definition.
            pub const ALL: &[$name] = &[$($name::$variant,)*];

            /// The enumerator with this number, if there is one.
            pub const fn from_value(value: $repr) -> Option<Self> {
                match value {
                    $($value => Some($name::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

numbered_enum! {
    /// `FX_CodePage`: corresponds to Windows Code Page Identifiers.
    /// <https://docs.microsoft.com/en-us/windows/win32/intl/code-page-identifiers>
    pub enum CodePage: u16 {
        /// `kDefANSI`
        DefAnsi = 0,
        /// `kSymbol`
        Symbol = 42,
        /// `kMSDOS_US`
        MsDosUs = 437,
        /// `kArabic_ASMO708`
        ArabicAsmo708 = 708,
        /// `kMSDOS_Greek1`
        MsDosGreek1 = 737,
        /// `kMSDOS_Baltic`
        MsDosBaltic = 775,
        /// `kMSDOS_WesternEuropean`
        MsDosWesternEuropean = 850,
        /// `kMSDOS_EasternEuropean`
        MsDosEasternEuropean = 852,
        /// `kMSDOS_Cyrillic`
        MsDosCyrillic = 855,
        /// `kMSDOS_Turkish`
        MsDosTurkish = 857,
        /// `kMSDOS_Portuguese`
        MsDosPortuguese = 860,
        /// `kMSDOS_Icelandic`
        MsDosIcelandic = 861,
        /// `kMSDOS_Hebrew`
        MsDosHebrew = 862,
        /// `kMSDOS_FrenchCanadian`
        MsDosFrenchCanadian = 863,
        /// `kMSDOS_Arabic`
        MsDosArabic = 864,
        /// `kMSDOS_Norwegian`
        MsDosNorwegian = 865,
        /// `kMSDOS_Russian`
        MsDosRussian = 866,
        /// `kMSDOS_Greek2`
        MsDosGreek2 = 869,
        /// `kMSDOS_Thai`
        MsDosThai = 874,
        /// `kShiftJIS`
        ShiftJis = 932,
        /// `kChineseSimplified`
        ChineseSimplified = 936,
        /// `kHangul`
        Hangul = 949,
        /// `kChineseTraditional`
        ChineseTraditional = 950,
        /// `kUTF16LE`
        Utf16Le = 1200,
        /// `kUTF16BE`
        Utf16Be = 1201,
        /// `kMSWin_EasternEuropean`
        MsWinEasternEuropean = 1250,
        /// `kMSWin_Cyrillic`
        MsWinCyrillic = 1251,
        /// `kMSWin_WesternEuropean`
        MsWinWesternEuropean = 1252,
        /// `kMSWin_Greek`
        MsWinGreek = 1253,
        /// `kMSWin_Turkish`
        MsWinTurkish = 1254,
        /// `kMSWin_Hebrew`
        MsWinHebrew = 1255,
        /// `kMSWin_Arabic`
        MsWinArabic = 1256,
        /// `kMSWin_Baltic`
        MsWinBaltic = 1257,
        /// `kMSWin_Vietnamese`
        MsWinVietnamese = 1258,
        /// `kJohab`
        Johab = 1361,
        /// `kMAC_Roman`
        MacRoman = 10000,
        /// `kMAC_ShiftJIS`
        MacShiftJis = 10001,
        /// `kMAC_ChineseTraditional`
        MacChineseTraditional = 10002,
        /// `kMAC_Korean`
        MacKorean = 10003,
        /// `kMAC_Arabic`
        MacArabic = 10004,
        /// `kMAC_Hebrew`
        MacHebrew = 10005,
        /// `kMAC_Greek`
        MacGreek = 10006,
        /// `kMAC_Cyrillic`
        MacCyrillic = 10007,
        /// `kMAC_ChineseSimplified`
        MacChineseSimplified = 10008,
        /// `kMAC_Thai`
        MacThai = 10021,
        /// `kMAC_EasternEuropean`
        MacEasternEuropean = 10029,
        /// `kMAC_Turkish`
        MacTurkish = 10081,
        /// `kUTF8`
        Utf8 = 65001,
        /// `kFailure`
        Failure = 65535,
    }
}

numbered_enum! {
    /// `FX_Charset`: corresponds to Windows GDI Character Set Identifiers.
    /// <https://docs.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-logfonta>
    pub enum Charset: u8 {
        /// `kANSI`
        Ansi = 0,
        /// `kDefault`
        Default = 1,
        /// `kSymbol`
        Symbol = 2,
        /// `kMAC_Roman`
        MacRoman = 77,
        /// `kMAC_ShiftJIS`
        MacShiftJis = 78,
        /// `kMAC_Korean`
        MacKorean = 79,
        /// `kMAC_ChineseSimplified`
        MacChineseSimplified = 80,
        /// `kMAC_ChineseTraditional`
        MacChineseTraditional = 81,
        /// `kMAC_Hebrew`
        MacHebrew = 83,
        /// `kMAC_Arabic`
        MacArabic = 84,
        /// `kMAC_Greek`
        MacGreek = 85,
        /// `kMAC_Turkish`
        MacTurkish = 86,
        /// `kMAC_Thai`
        MacThai = 87,
        /// `kMAC_EasternEuropean`
        MacEasternEuropean = 88,
        /// `kMAC_Cyrillic`
        MacCyrillic = 89,
        /// `kShiftJIS`
        ShiftJis = 128,
        /// `kHangul`
        Hangul = 129,
        /// `kJohab`
        Johab = 130,
        /// `kChineseSimplified`
        ChineseSimplified = 134,
        /// `kChineseTraditional`
        ChineseTraditional = 136,
        /// `kMSWin_Greek`
        MsWinGreek = 161,
        /// `kMSWin_Turkish`
        MsWinTurkish = 162,
        /// `kMSWin_Vietnamese`
        MsWinVietnamese = 163,
        /// `kMSWin_Hebrew`
        MsWinHebrew = 177,
        /// `kMSWin_Arabic`
        MsWinArabic = 178,
        /// `kMSWin_Baltic`
        MsWinBaltic = 186,
        /// `kMSWin_Cyrillic`
        MsWinCyrillic = 204,
        /// `kThai`
        Thai = 222,
        /// `kMSWin_EasternEuropean`
        MsWinEasternEuropean = 238,
        /// `kUS`
        Us = 254,
        /// `kOEM`
        Oem = 255,
    }
}

numbered_enum! {
    /// `FX_CharsetFlag`: compact representation for a set of [`Charset`]
    /// values. Each enumerator is one bit; a set is the bits of its members
    /// (`Mask<FX_CharsetFlag>` in PDFium).
    pub enum CharsetFlag: u32 {
        /// `kNone`
        None = 0,
        /// `kANSI`
        Ansi = 0x1,
        /// `kSymbol`
        Symbol = 0x2,
        /// `kShiftJIS`
        ShiftJis = 0x4,
        /// `kHangul`
        Hangul = 0x8,
        /// `kJohab`
        Johab = 0x10,
        /// `kChineseSimplified`
        ChineseSimplified = 0x20,
        /// `kChineseTraditional`
        ChineseTraditional = 0x40,
        /// `kMSWin_Greek`
        MsWinGreek = 0x80,
        /// `kMSWin_Turkish`
        MsWinTurkish = 0x100,
        /// `kMSWin_Vietnamese`
        MsWinVietnamese = 0x200,
        /// `kMSWin_Hebrew`
        MsWinHebrew = 0x400,
        /// `kMSWin_Arabic`
        MsWinArabic = 0x800,
        /// `kMSWin_Baltic`
        MsWinBaltic = 0x1000,
        /// `kMSWin_Cyrillic`
        MsWinCyrillic = 0x2000,
        /// `kThai`
        Thai = 0x4000,
        /// `kMSWin_EasternEuropean`
        MsWinEasternEuropean = 0x8000,
        /// `kOEM`
        Oem = 0x10000,
    }
}

/// `FX_CharsetUnicodes`: hi-bytes to Unicode code point mapping for a code
/// page. `unicodes[b - 0x80]` is the character of the byte `b`, or 0 where
/// the code page has none.
#[derive(Debug, Clone, Copy)]
pub struct CharsetUnicodes {
    /// `charset_`
    pub charset: Charset,
    /// `unicodes_`
    pub unicodes: &'static [u16],
}

/// `kFX_CharsetUnicodes`
pub static CHARSET_UNICODES: [CharsetUnicodes; 8] = [
    CharsetUnicodes {
        charset: Charset::Thai,
        unicodes: &MSDOS_THAI_UNICODES,
    },
    CharsetUnicodes {
        charset: Charset::MsWinEasternEuropean,
        unicodes: &MSWIN_EASTERN_EUROPEAN_UNICODES,
    },
    CharsetUnicodes {
        charset: Charset::MsWinCyrillic,
        unicodes: &MSWIN_CYRILLIC_UNICODES,
    },
    CharsetUnicodes {
        charset: Charset::MsWinGreek,
        unicodes: &MSWIN_GREEK_UNICODES,
    },
    CharsetUnicodes {
        charset: Charset::MsWinTurkish,
        unicodes: &MSWIN_TURKISH_UNICODES,
    },
    CharsetUnicodes {
        charset: Charset::MsWinHebrew,
        unicodes: &MSWIN_HEBREW_UNICODES,
    },
    CharsetUnicodes {
        charset: Charset::MsWinArabic,
        unicodes: &MSWIN_ARABIC_UNICODES,
    },
    CharsetUnicodes {
        charset: Charset::MsWinBaltic,
        unicodes: &MSWIN_BALTIC_UNICODES,
    },
];

/// `FX_CHARSET_MAP`
struct CharsetMap {
    charset: Charset,
    codepage: CodePage,
}

const fn map(charset: Charset, codepage: CodePage) -> CharsetMap {
    CharsetMap { charset, codepage }
}

/// `kFXCharset2CodePageTable`, in ascending order of the character sets.
static CHARSET_2_CODE_PAGE_TABLE: [CharsetMap; 31] = [
    map(Charset::Ansi, CodePage::MsWinWesternEuropean),
    map(Charset::Default, CodePage::DefAnsi),
    map(Charset::Symbol, CodePage::Symbol),
    map(Charset::MacRoman, CodePage::MacRoman),
    map(Charset::MacShiftJis, CodePage::MacShiftJis),
    map(Charset::MacKorean, CodePage::MacKorean),
    map(
        Charset::MacChineseSimplified,
        CodePage::MacChineseSimplified,
    ),
    map(
        Charset::MacChineseTraditional,
        CodePage::MacChineseTraditional,
    ),
    map(Charset::MacHebrew, CodePage::MacHebrew),
    map(Charset::MacArabic, CodePage::MacArabic),
    map(Charset::MacGreek, CodePage::MacGreek),
    map(Charset::MacTurkish, CodePage::MacTurkish),
    map(Charset::MacThai, CodePage::MacThai),
    map(Charset::MacEasternEuropean, CodePage::MacEasternEuropean),
    map(Charset::MacCyrillic, CodePage::MacCyrillic),
    map(Charset::ShiftJis, CodePage::ShiftJis),
    map(Charset::Hangul, CodePage::Hangul),
    map(Charset::Johab, CodePage::Johab),
    map(Charset::ChineseSimplified, CodePage::ChineseSimplified),
    map(Charset::ChineseTraditional, CodePage::ChineseTraditional),
    map(Charset::MsWinGreek, CodePage::MsWinGreek),
    map(Charset::MsWinTurkish, CodePage::MsWinTurkish),
    map(Charset::MsWinVietnamese, CodePage::MsWinVietnamese),
    map(Charset::MsWinHebrew, CodePage::MsWinHebrew),
    map(Charset::MsWinArabic, CodePage::MsWinArabic),
    map(Charset::MsWinBaltic, CodePage::MsWinBaltic),
    map(Charset::MsWinCyrillic, CodePage::MsWinCyrillic),
    map(Charset::Thai, CodePage::MsDosThai),
    map(
        Charset::MsWinEasternEuropean,
        CodePage::MsWinEasternEuropean,
    ),
    map(Charset::Us, CodePage::MsDosUs),
    map(Charset::Oem, CodePage::MsDosWesternEuropean),
];

/// `FX_GetACP`: the code page of the system. Outside Windows that is always
/// [`CodePage::DefAnsi`].
pub fn get_acp() -> CodePage {
    CodePage::DefAnsi
}

/// `FX_GetCodePageFromCharset`: the code page of a character set.
///
/// The original gives `kFailure` for a number that is no character set; a
/// [`Charset`] is always one, and every one has a code page, so
/// [`CodePage::Failure`] does not come out of this.
pub fn get_code_page_from_charset(charset: Charset) -> CodePage {
    // `std::ranges::lower_bound` and a comparison with what it found.
    let result = CHARSET_2_CODE_PAGE_TABLE.partition_point(|it| it.charset < charset);
    match CHARSET_2_CODE_PAGE_TABLE.get(result) {
        Some(it) if it.charset == charset => it.codepage,
        _ => CodePage::Failure,
    }
}

/// `FX_GetCharsetFromCodePage`: the first character set that has the code
/// page; [`Charset::Ansi`] when none has.
pub fn get_charset_from_code_page(codepage: CodePage) -> Charset {
    CHARSET_2_CODE_PAGE_TABLE
        .iter()
        .find(|it| it.codepage == codepage)
        .map_or(Charset::Ansi, |it| it.charset)
}

/// `FX_GetCharsetFromInt`: the character set with this number;
/// [`Charset::Ansi`] when there is none.
pub fn get_charset_from_int(value: i32) -> Charset {
    u8::try_from(value)
        .ok()
        .and_then(Charset::from_value)
        .unwrap_or(Charset::Ansi)
}

/// `FX_CharsetFlagForCharset`: the bit that stands for a character set in a
/// set of them; [`CharsetFlag::None`] for the character sets that have no
/// bit.
pub fn charset_flag_for_charset(charset: Charset) -> CharsetFlag {
    match charset {
        Charset::Ansi => CharsetFlag::Ansi,
        Charset::Symbol => CharsetFlag::Symbol,
        Charset::ShiftJis => CharsetFlag::ShiftJis,
        Charset::Hangul => CharsetFlag::Hangul,
        Charset::Johab => CharsetFlag::Johab,
        Charset::ChineseSimplified => CharsetFlag::ChineseSimplified,
        Charset::ChineseTraditional => CharsetFlag::ChineseTraditional,
        Charset::MsWinGreek => CharsetFlag::MsWinGreek,
        Charset::MsWinTurkish => CharsetFlag::MsWinTurkish,
        Charset::MsWinVietnamese => CharsetFlag::MsWinVietnamese,
        Charset::MsWinHebrew => CharsetFlag::MsWinHebrew,
        Charset::MsWinArabic => CharsetFlag::MsWinArabic,
        Charset::MsWinBaltic => CharsetFlag::MsWinBaltic,
        Charset::MsWinCyrillic => CharsetFlag::MsWinCyrillic,
        Charset::Thai => CharsetFlag::Thai,
        Charset::MsWinEasternEuropean => CharsetFlag::MsWinEasternEuropean,
        Charset::Oem => CharsetFlag::Oem,
        _ => CharsetFlag::None,
    }
}

/// `FX_CharSetIsCJK`
pub fn char_set_is_cjk(charset: Charset) -> bool {
    charset == Charset::ChineseSimplified
        || charset == Charset::ChineseTraditional
        || charset == Charset::Hangul
        || charset == Charset::ShiftJis
}

/// `FX_WideCharToMultiByte`: writes the bytes of `wstr` into `buf` as far as
/// it has room, and returns the number of bytes there are, which may be more
/// than `buf` holds. Call it with an empty `buf` to learn the size.
///
/// Outside Windows the code page plays no part: every character below
/// U+0100 becomes the byte with its number, and every other character is
/// left out.
pub fn wide_char_to_multi_byte(_codepage: CodePage, wstr: &str, buf: &mut [u8]) -> usize {
    let mut len = 0;
    for wch in wstr.chars() {
        if let Ok(byte) = u8::try_from(u32::from(wch)) {
            if let Some(slot) = buf.get_mut(len) {
                *slot = byte;
            }
            len += 1;
        }
    }
    len
}

/// `FX_MultiByteToWideChar`: writes the characters of `bstr` into `buf` as
/// far as it has room, and returns the number of characters there are, which
/// may be more than `buf` holds. Call it with an empty `buf` to learn the
/// size.
///
/// Outside Windows the code page plays no part: every byte becomes the
/// character with its number.
pub fn multi_byte_to_wide_char(_codepage: CodePage, bstr: &[u8], buf: &mut [char]) -> usize {
    let mut wlen = 0;
    for &byte in bstr {
        if let Some(slot) = buf.get_mut(wlen) {
            *slot = char::from(byte);
        }
        wlen += 1;
    }
    wlen
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/fx_codepage_unittest.cpp

    use super::*;

    #[test]
    fn get_acp() {
        assert_eq!(CodePage::DefAnsi, super::get_acp());
    }

    #[test]
    fn get_code_page_from_charset() {
        use super::get_code_page_from_charset;
        assert_eq!(
            CodePage::MsWinWesternEuropean,
            get_code_page_from_charset(Charset::Ansi)
        );
        assert_eq!(
            CodePage::ShiftJis,
            get_code_page_from_charset(Charset::ShiftJis)
        );
        assert_eq!(
            CodePage::Hangul,
            get_code_page_from_charset(Charset::Hangul)
        );
        assert_eq!(
            CodePage::ChineseSimplified,
            get_code_page_from_charset(Charset::ChineseSimplified)
        );
        assert_eq!(
            CodePage::ChineseTraditional,
            get_code_page_from_charset(Charset::ChineseTraditional)
        );
        assert_eq!(
            CodePage::MsWinCyrillic,
            get_code_page_from_charset(Charset::MsWinCyrillic)
        );
        assert_eq!(
            CodePage::MsDosThai,
            get_code_page_from_charset(Charset::Thai)
        );
        assert_eq!(
            CodePage::MsWinEasternEuropean,
            get_code_page_from_charset(Charset::MsWinEasternEuropean)
        );

        // Invalid charset returns kFailure: the original asks for
        // `FX_Charset{253}`, which here is no `Charset` at all.
        assert_eq!(None, Charset::from_value(253));
    }

    #[test]
    fn get_charset_from_code_page() {
        use super::get_charset_from_code_page;
        assert_eq!(
            Charset::Ansi,
            get_charset_from_code_page(CodePage::MsWinWesternEuropean)
        );
        assert_eq!(
            Charset::ShiftJis,
            get_charset_from_code_page(CodePage::ShiftJis)
        );
        assert_eq!(
            Charset::Hangul,
            get_charset_from_code_page(CodePage::Hangul)
        );
        assert_eq!(
            Charset::ChineseSimplified,
            get_charset_from_code_page(CodePage::ChineseSimplified)
        );
        assert_eq!(
            Charset::ChineseTraditional,
            get_charset_from_code_page(CodePage::ChineseTraditional)
        );
        assert_eq!(
            Charset::MsWinCyrillic,
            get_charset_from_code_page(CodePage::MsWinCyrillic)
        );
        assert_eq!(
            Charset::Thai,
            get_charset_from_code_page(CodePage::MsDosThai)
        );
        assert_eq!(
            Charset::MsWinEasternEuropean,
            get_charset_from_code_page(CodePage::MsWinEasternEuropean)
        );

        // Unknown codepage defaults to kANSI.
        assert_eq!(Charset::Ansi, get_charset_from_code_page(CodePage::Failure));
    }

    #[test]
    fn get_charset_from_int() {
        use super::get_charset_from_int;
        assert_eq!(Charset::Ansi, get_charset_from_int(0));
        assert_eq!(Charset::Default, get_charset_from_int(1));
        assert_eq!(Charset::Symbol, get_charset_from_int(2));
        assert_eq!(Charset::MacRoman, get_charset_from_int(77));
        assert_eq!(Charset::MacShiftJis, get_charset_from_int(78));
        assert_eq!(Charset::ShiftJis, get_charset_from_int(128));
        assert_eq!(Charset::Hangul, get_charset_from_int(129));
        assert_eq!(Charset::Johab, get_charset_from_int(130));
        assert_eq!(Charset::ChineseSimplified, get_charset_from_int(134));
        assert_eq!(Charset::ChineseTraditional, get_charset_from_int(136));
        assert_eq!(Charset::MsWinGreek, get_charset_from_int(161));
        assert_eq!(Charset::MsWinTurkish, get_charset_from_int(162));
        assert_eq!(Charset::MsWinVietnamese, get_charset_from_int(163));
        assert_eq!(Charset::MsWinHebrew, get_charset_from_int(177));
        assert_eq!(Charset::MsWinArabic, get_charset_from_int(178));
        assert_eq!(Charset::MsWinBaltic, get_charset_from_int(186));
        assert_eq!(Charset::MsWinCyrillic, get_charset_from_int(204));
        assert_eq!(Charset::Thai, get_charset_from_int(222));
        assert_eq!(Charset::MsWinEasternEuropean, get_charset_from_int(238));
        assert_eq!(Charset::Oem, get_charset_from_int(255));

        // Invalid values return kANSI.
        assert_eq!(Charset::Ansi, get_charset_from_int(-1));
        assert_eq!(Charset::Ansi, get_charset_from_int(999));
    }

    #[test]
    fn charset_flag_for_charset() {
        use super::charset_flag_for_charset;
        assert_eq!(CharsetFlag::Ansi, charset_flag_for_charset(Charset::Ansi));
        assert_eq!(
            CharsetFlag::Symbol,
            charset_flag_for_charset(Charset::Symbol)
        );
        assert_eq!(
            CharsetFlag::ShiftJis,
            charset_flag_for_charset(Charset::ShiftJis)
        );
        assert_eq!(
            CharsetFlag::Hangul,
            charset_flag_for_charset(Charset::Hangul)
        );
        assert_eq!(CharsetFlag::Johab, charset_flag_for_charset(Charset::Johab));
        assert_eq!(
            CharsetFlag::ChineseSimplified,
            charset_flag_for_charset(Charset::ChineseSimplified)
        );
        assert_eq!(
            CharsetFlag::ChineseTraditional,
            charset_flag_for_charset(Charset::ChineseTraditional)
        );
        assert_eq!(
            CharsetFlag::MsWinGreek,
            charset_flag_for_charset(Charset::MsWinGreek)
        );
        assert_eq!(
            CharsetFlag::MsWinTurkish,
            charset_flag_for_charset(Charset::MsWinTurkish)
        );
        assert_eq!(
            CharsetFlag::MsWinVietnamese,
            charset_flag_for_charset(Charset::MsWinVietnamese)
        );
        assert_eq!(
            CharsetFlag::MsWinHebrew,
            charset_flag_for_charset(Charset::MsWinHebrew)
        );
        assert_eq!(
            CharsetFlag::MsWinArabic,
            charset_flag_for_charset(Charset::MsWinArabic)
        );
        assert_eq!(
            CharsetFlag::MsWinBaltic,
            charset_flag_for_charset(Charset::MsWinBaltic)
        );
        assert_eq!(
            CharsetFlag::MsWinCyrillic,
            charset_flag_for_charset(Charset::MsWinCyrillic)
        );
        assert_eq!(CharsetFlag::Thai, charset_flag_for_charset(Charset::Thai));
        assert_eq!(
            CharsetFlag::MsWinEasternEuropean,
            charset_flag_for_charset(Charset::MsWinEasternEuropean)
        );
        assert_eq!(CharsetFlag::Oem, charset_flag_for_charset(Charset::Oem));

        // Charsets without an explicit flag return kNone. The original also
        // asks for `FX_Charset{253}`, which here is no `Charset` at all.
        assert_eq!(
            CharsetFlag::None,
            charset_flag_for_charset(Charset::Default)
        );
        assert_eq!(CharsetFlag::None, charset_flag_for_charset(Charset::Us));
    }

    #[test]
    fn char_set_is_cjk() {
        use super::char_set_is_cjk;
        assert!(char_set_is_cjk(Charset::ShiftJis));
        assert!(char_set_is_cjk(Charset::Hangul));
        assert!(char_set_is_cjk(Charset::ChineseSimplified));
        assert!(char_set_is_cjk(Charset::ChineseTraditional));

        assert!(!char_set_is_cjk(Charset::Ansi));
        assert!(!char_set_is_cjk(Charset::Symbol));
        assert!(!char_set_is_cjk(Charset::MsWinCyrillic));
        assert!(!char_set_is_cjk(Charset::Thai));
        assert!(!char_set_is_cjk(Charset::MsWinEasternEuropean));
    }

    #[test]
    fn character_conversion() {
        let mut mb_buf = [0u8; 4];
        assert_eq!(
            4,
            wide_char_to_multi_byte(CodePage::DefAnsi, "Test", &mut mb_buf)
        );
        assert_eq!([b'T', b'e', b's', b't'], mb_buf);

        let mut wide_buf = ['\0'; 4];
        assert_eq!(
            4,
            multi_byte_to_wide_char(CodePage::DefAnsi, b"Test", &mut wide_buf)
        );
        assert_eq!(['T', 'e', 's', 't'], wide_buf);
    }
}

#[cfg(test)]
mod data_tests {
    // Not in the original: the enumerations and tables against PDFium's.

    use super::*;
    use crate::cxx_reference::{Fnv, reference};

    #[test]
    fn enumerators() {
        fn ascending<T: PartialOrd>(all: &[T]) -> bool {
            all.windows(2).all(|pair| pair[0] < pair[1])
        }
        assert_eq!(49, CodePage::ALL.len());
        assert_eq!(31, Charset::ALL.len());
        assert_eq!(18, CharsetFlag::ALL.len());
        assert!(ascending(CodePage::ALL));
        assert!(ascending(Charset::ALL));
        assert!(ascending(CharsetFlag::ALL));

        for &codepage in CodePage::ALL {
            assert_eq!(Some(codepage), CodePage::from_value(codepage as u16));
        }
        for &charset in Charset::ALL {
            assert_eq!(Some(charset), Charset::from_value(charset as u8));
        }
        for &flag in CharsetFlag::ALL {
            assert_eq!(Some(flag), CharsetFlag::from_value(flag as u32));
            assert!((flag as u32).count_ones() <= 1);
        }
        assert_eq!(None, CodePage::from_value(1));
        assert_eq!(None, Charset::from_value(3));
        assert_eq!(None, CharsetFlag::from_value(3));

        // `FX_GetCodePageFromCharset` searches the table by bisection.
        assert!(
            CHARSET_2_CODE_PAGE_TABLE
                .windows(2)
                .all(|pair| pair[0].charset < pair[1].charset)
        );
        // Every character set is in the table.
        assert_eq!(Charset::ALL.len(), CHARSET_2_CODE_PAGE_TABLE.len());
    }

    #[test]
    fn conversion_into_short_buffers() {
        // U+0100 and above have no byte and are left out, not replaced.
        let wide = "Té\u{100}\u{ff}中\u{7f}\u{80}🎨\0A";
        assert_eq!(7, wide_char_to_multi_byte(CodePage::DefAnsi, wide, &mut []));
        let mut buf = [0xaa; 3];
        assert_eq!(7, wide_char_to_multi_byte(CodePage::Utf8, wide, &mut buf));
        assert_eq!([0x54, 0xe9, 0xff], buf);
        let mut buf = [0xaa; 8];
        assert_eq!(
            7,
            wide_char_to_multi_byte(CodePage::ShiftJis, wide, &mut buf)
        );
        assert_eq!([0x54, 0xe9, 0xff, 0x7f, 0x80, 0x00, 0x41, 0xaa], buf);

        let narrow = [0x54, 0x65, 0x00, 0x7f, 0x80, 0xe9, 0xff];
        assert_eq!(
            7,
            multi_byte_to_wide_char(CodePage::DefAnsi, &narrow, &mut [])
        );
        let mut buf = ['\u{fffd}'; 8];
        assert_eq!(
            7,
            multi_byte_to_wide_char(CodePage::MsWinCyrillic, &narrow, &mut buf)
        );
        assert_eq!(
            ['T', 'e', '\0', '\u{7f}', '\u{80}', 'é', 'ÿ', '\u{fffd}'],
            buf
        );
    }

    #[test]
    fn matches_cxx_reference() {
        let charset_unicodes: Vec<String> = CHARSET_UNICODES
            .iter()
            .enumerate()
            .map(|(i, it)| {
                format!(
                    "charset_unicodes {i} {} {} {:016x}",
                    it.charset as u8,
                    it.unicodes.len(),
                    Fnv::of_words(it.unicodes.iter().copied())
                )
            })
            .collect();
        assert_eq!(reference("charset_unicodes"), charset_unicodes);

        let charsets: Vec<String> = (0..=255)
            .filter(|&v| get_charset_from_int(v) as i32 == v)
            .map(|v| {
                let charset = get_charset_from_int(v);
                format!(
                    "charset {v} {} {} {}",
                    get_code_page_from_charset(charset) as u16,
                    charset_flag_for_charset(charset) as u32,
                    u8::from(char_set_is_cjk(charset))
                )
            })
            .collect();
        assert_eq!(reference("charset"), charsets);
        assert_eq!(Charset::ALL.len(), charsets.len());

        let codepages: Vec<String> = CodePage::ALL
            .iter()
            .map(|&codepage| {
                format!(
                    "codepage {} {}",
                    codepage as u16,
                    get_charset_from_code_page(codepage) as u8
                )
            })
            .collect();
        assert_eq!(reference("codepage"), codepages);

        let mut fnv = Fnv::new();
        (-1000..=1000).for_each(|v| fnv.byte(get_charset_from_int(v) as u8));
        assert_eq!(
            reference("charset_from_int"),
            [format!("charset_from_int -1000 1000 {:016x}", fnv.0)]
        );

        // Over every number, where the C++ casts: a number that is no
        // enumerator takes the way of the original that an enumerator
        // cannot take here.
        let mut fnv = Fnv::new();
        for v in 0..=u8::MAX {
            let codepage = Charset::from_value(v).map_or(CodePage::Failure, |charset| {
                get_code_page_from_charset(charset)
            });
            fnv.word(codepage as u16);
        }
        assert_eq!(
            reference("code_page_from_charset"),
            [format!("code_page_from_charset 0 255 {:016x}", fnv.0)]
        );

        let mut fnv = Fnv::new();
        for v in 0..=u16::MAX {
            let charset = CodePage::from_value(v).map_or(Charset::Ansi, |codepage| {
                get_charset_from_code_page(codepage)
            });
            fnv.byte(charset as u8);
        }
        assert_eq!(
            reference("charset_from_code_page"),
            [format!("charset_from_code_page 0 65535 {:016x}", fnv.0)]
        );

        assert_eq!(reference("acp"), [format!("acp {}", get_acp() as u16)]);

        // `kWide` and `kNarrow` of tools/gen_unicode.py.
        let wide = "Té\u{100}\u{ff}中\u{7f}\u{80}🎨\0A";
        let narrow = [0x54, 0x65, 0x00, 0x7f, 0x80, 0xe9, 0xff];
        let mut to_multi_byte = Vec::new();
        let mut to_wide_char = Vec::new();
        for size in [0, 3, 16] {
            let mut buf = vec![0xaa_u8; size];
            let result = wide_char_to_multi_byte(CodePage::DefAnsi, wide, &mut buf);
            let hex: String = buf.iter().map(|b| format!("{b:02x}")).collect();
            to_multi_byte.push(format!("wide_char_to_multi_byte {size} {result} {hex}"));

            let mut buf = vec!['\u{fffd}'; size];
            let result = multi_byte_to_wide_char(CodePage::DefAnsi, &narrow, &mut buf);
            let hex: String = buf.iter().map(|&c| format!("{:04x}", c as u32)).collect();
            to_wide_char.push(format!("multi_byte_to_wide_char {size} {result} {hex}"));
        }
        assert_eq!(reference("wide_char_to_multi_byte"), to_multi_byte);
        assert_eq!(reference("multi_byte_to_wide_char"), to_wide_char);
    }
}
