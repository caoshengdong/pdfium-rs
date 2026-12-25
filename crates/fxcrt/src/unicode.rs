// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/fx_unicode.cpp, fx_unicode.h, fx_ucddata.inc

//! PDFium's own character properties (`pdfium::unicode`): bidi class, mirror
//! character, character type and line break property of the characters of the
//! Basic Multilingual Plane.
//!
//! The data is that of `fx_ucddata.inc`, not that of a current Unicode
//! Character Database, so that text comes out as it does from PDFium. It is
//! kept in `unicode_data.rs`, which `tools/gen_unicode.py` writes; the layout
//! is described there.
//!
//! In PDFium [`CharType`], [`BreakProperty`] and their accessors are compiled
//! only with XFA. They are here because they are columns of the same table.

use crate::unicode_data::{
    BIDI_MIRROR, BLOCK_BITS, MIRROR_INDEX, MIRRORED, PROPERTY_BLOCKS, PROPERTY_COUNT,
    PROPERTY_INDEX, PROPERTY_VALUES,
};

/// `pdfium::unicode::BidiClass`: the bidirectional class of a character.
///
/// The order matters: less-than and greater-than comparisons are used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum BidiClass {
    /// `kON`: Other Neutral
    On = 0,
    /// `kL`: Left Letter
    L = 1,
    /// `kR`: Right Letter
    R = 2,
    /// `kAN`: Arabic Number
    An = 3,
    /// `kEN`: European Number
    En = 4,
    /// `kAL`: Arabic Letter
    Al = 5,
    /// `kNSM`: Non-spacing Mark
    Nsm = 6,
    /// `kCS`: Common Number Separator
    Cs = 7,
    /// `kES`: European Separator
    Es = 8,
    /// `kET`: European Number Terminator
    Et = 9,
    /// `kBN`: Boundary Neutral
    Bn = 10,
    /// `kS`: Segment Separator
    S = 11,
    /// `kWS`: Whitespace
    Ws = 12,
    /// `kB`: Paragraph Separator
    B = 13,
    /// `kRLO`: Right-to-Left Override
    Rlo = 14,
    /// `kRLE`: Right-to-Left Embedding
    Rle = 15,
    /// `kLRO`: Left-to-Right Override
    Lro = 16,
    /// `kLRE`: Left-to-Right Embedding
    Lre = 17,
    /// `kPDF`: Pop Directional Format
    Pdf = 18,
}

impl BidiClass {
    /// `kN`: another name of [`BidiClass::On`].
    pub const N: BidiClass = BidiClass::On;

    const ALL: [BidiClass; 19] = [
        BidiClass::On,
        BidiClass::L,
        BidiClass::R,
        BidiClass::An,
        BidiClass::En,
        BidiClass::Al,
        BidiClass::Nsm,
        BidiClass::Cs,
        BidiClass::Es,
        BidiClass::Et,
        BidiClass::Bn,
        BidiClass::S,
        BidiClass::Ws,
        BidiClass::B,
        BidiClass::Rlo,
        BidiClass::Rle,
        BidiClass::Lro,
        BidiClass::Lre,
        BidiClass::Pdf,
    ];
}

/// `pdfium::unicode::BreakProperty`: the line break property of a character,
/// as defined in <http://www.unicode.org/reports/tr14>.
///
/// Analogous to `ULineBreak` in ICU's `uchar.h`, but in another order, and a
/// subset that lacks some more recent additions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum BreakProperty {
    /// `kOP`
    Op = 0,
    /// `kCL`
    Cl = 1,
    /// `kQU`
    Qu = 2,
    /// `kGL`
    Gl = 3,
    /// `kNS`
    Ns = 4,
    /// `kEX`
    Ex = 5,
    /// `kSY`
    Sy = 6,
    /// `kIS`
    Is = 7,
    /// `kPR`
    Pr = 8,
    /// `kPO`
    Po = 9,
    /// `kNU`
    Nu = 10,
    /// `kAL`
    Al = 11,
    /// `kID`
    Id = 12,
    /// `kIN`
    In = 13,
    /// `kHY`
    Hy = 14,
    /// `kBA`
    Ba = 15,
    /// `kBB`
    Bb = 16,
    /// `kB2`
    B2 = 17,
    /// `kZW`
    Zw = 18,
    /// `kCM`
    Cm = 19,
    /// `kWJ`
    Wj = 20,
    /// `kH2`
    H2 = 21,
    /// `kH3`
    H3 = 22,
    /// `kJL`
    Jl = 23,
    /// `kJV`
    Jv = 24,
    /// `kJT`
    Jt = 25,
    /// `kBK`
    Bk = 26,
    /// `kCR`
    Cr = 27,
    /// `kLF`
    Lf = 28,
    /// `kNL`
    Nl = 29,
    /// `kSA`
    Sa = 30,
    /// `kSG`
    Sg = 31,
    /// `kCB`
    Cb = 32,
    /// `kXX`
    Xx = 33,
    /// `kAI`
    Ai = 34,
    /// `kSP`
    Sp = 35,
    /// `kNONE`
    None = 36,
    /// `kTB`
    Tb = 37,
}

impl BreakProperty {
    const ALL: [BreakProperty; 38] = [
        BreakProperty::Op,
        BreakProperty::Cl,
        BreakProperty::Qu,
        BreakProperty::Gl,
        BreakProperty::Ns,
        BreakProperty::Ex,
        BreakProperty::Sy,
        BreakProperty::Is,
        BreakProperty::Pr,
        BreakProperty::Po,
        BreakProperty::Nu,
        BreakProperty::Al,
        BreakProperty::Id,
        BreakProperty::In,
        BreakProperty::Hy,
        BreakProperty::Ba,
        BreakProperty::Bb,
        BreakProperty::B2,
        BreakProperty::Zw,
        BreakProperty::Cm,
        BreakProperty::Wj,
        BreakProperty::H2,
        BreakProperty::H3,
        BreakProperty::Jl,
        BreakProperty::Jv,
        BreakProperty::Jt,
        BreakProperty::Bk,
        BreakProperty::Cr,
        BreakProperty::Lf,
        BreakProperty::Nl,
        BreakProperty::Sa,
        BreakProperty::Sg,
        BreakProperty::Cb,
        BreakProperty::Xx,
        BreakProperty::Ai,
        BreakProperty::Sp,
        BreakProperty::None,
        BreakProperty::Tb,
    ];
}

/// `pdfium::unicode::CharType`: what kind of character it is for text layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum CharType {
    /// `kUnknown`
    Unknown = 0,
    /// `kTab`
    Tab = 1,
    /// `kSpace`
    Space = 2,
    /// `kControl`
    Control = 3,
    /// `kCombination`
    Combination = 4,
    /// `kNumeric`
    Numeric = 5,
    /// `kNormal`
    Normal = 6,
    /// `kArabicAlef`
    ArabicAlef = 7,
    /// `kArabicSpecial`
    ArabicSpecial = 8,
    /// `kArabicDistortion`
    ArabicDistortion = 9,
    /// `kArabicNormal`
    ArabicNormal = 10,
    /// `kArabicForm`
    ArabicForm = 11,
    /// `kArabic`
    Arabic = 12,
}

impl CharType {
    const ALL: [CharType; 13] = [
        CharType::Unknown,
        CharType::Tab,
        CharType::Space,
        CharType::Control,
        CharType::Combination,
        CharType::Numeric,
        CharType::Normal,
        CharType::ArabicAlef,
        CharType::ArabicSpecial,
        CharType::ArabicDistortion,
        CharType::ArabicNormal,
        CharType::ArabicForm,
        CharType::Arabic,
    ];
}

/// `pdfium::unicode::kRightSingleQuotationMark`
pub const RIGHT_SINGLE_QUOTATION_MARK: char = '\u{2019}';

/// `pdfium::unicode::kLineSeparator`
pub const LINE_SEPARATOR: char = '\u{2028}';

/// `pdfium::unicode::kParagraphSeparator`
pub const PARAGRAPH_SEPARATOR: char = '\u{2029}';

/// `pdfium::unicode::kBoxDrawingsLightVerical` (spelled as in PDFium)
pub const BOX_DRAWINGS_LIGHT_VERICAL: char = '\u{2502}';

/// `pdfium::unicode::kZeroWidthNoBreakSpace`
pub const ZERO_WIDTH_NO_BREAK_SPACE: char = '\u{feff}';

// The format of the values of `PROPERTY_VALUES`. `tools/gen_unicode.py`
// has the same numbers.
const BIDI_CLASS_BIT_COUNT: u32 = 5;
const BIDI_CLASS_BIT_MASK: u16 = (1 << BIDI_CLASS_BIT_COUNT) - 1;

const CHAR_TYPE_BIT_POS: u32 = 5;
const CHAR_TYPE_BIT_COUNT: u32 = 4;
const CHAR_TYPE_BIT_MASK: u16 = ((1 << CHAR_TYPE_BIT_COUNT) - 1) << CHAR_TYPE_BIT_POS;

const BREAK_TYPE_BIT_POS: u32 = 9;

const BLOCK_MASK: u32 = (1 << BLOCK_BITS) - 1;

/// `GetUnicodeProperties` and `GetExtendedUnicodeProperties`: the properties
/// of a character of the Basic Multilingual Plane, in the format of
/// `PROPERTY_VALUES`; `None` for any other.
///
/// It takes a number so that the surrogates, which have entries in the table
/// but are no `char`, can be looked up by the tests.
fn get_unicode_properties(wch: u32) -> Option<u16> {
    let idx = usize::try_from(wch).ok()?;
    if idx >= PROPERTY_COUNT {
        return None;
    }
    let block = usize::from(*PROPERTY_INDEX.get(idx >> BLOCK_BITS)?);
    let value = *PROPERTY_BLOCKS.get((block << BLOCK_BITS) | (wch & BLOCK_MASK) as usize)?;
    PROPERTY_VALUES.get(usize::from(value)).copied()
}

/// The index into `kFXTextLayoutBidiMirror` of a character: the mirror field
/// of its entry in `kTextLayoutCodeProperties`, where `kMirrorMax` stands for
/// `None`.
fn get_mirror_index(wch: u32) -> Option<usize> {
    let code = u16::try_from(wch).ok()?;
    let at = MIRRORED.binary_search(&code).ok()?;
    MIRROR_INDEX.get(at).map(|&idx| usize::from(idx))
}

/// `pdfium::unicode::GetMirrorChar`: the character that takes the place of
/// `wch` in text running right to left, such as `)` for `(`; `wch` itself
/// when it has none.
pub fn get_mirror_char(wch: char) -> char {
    get_mirror_index(u32::from(wch))
        .and_then(|idx| BIDI_MIRROR.get(idx))
        .and_then(|&mirror| char::from_u32(u32::from(mirror)))
        .unwrap_or(wch)
}

fn bidi_class_of(wch: u32) -> BidiClass {
    let Some(prop) = get_unicode_properties(wch) else {
        return BidiClass::On;
    };
    let result = usize::from(prop & BIDI_CLASS_BIT_MASK);
    debug_assert!(result <= BidiClass::Pdf as usize);
    BidiClass::ALL.get(result).copied().unwrap_or(BidiClass::On)
}

fn char_type_of(wch: u32) -> CharType {
    // `GetExtendedUnicodeProperties` gives 0 outside the table.
    let prop = get_unicode_properties(wch).unwrap_or(0);
    let result = usize::from((prop & CHAR_TYPE_BIT_MASK) >> CHAR_TYPE_BIT_POS);
    debug_assert!(result <= CharType::Arabic as usize);
    CharType::ALL
        .get(result)
        .copied()
        .unwrap_or(CharType::Unknown)
}

fn break_property_of(wch: u32) -> BreakProperty {
    // `GetExtendedUnicodeProperties` gives 0 outside the table.
    let prop = get_unicode_properties(wch).unwrap_or(0);
    let result = usize::from(prop >> BREAK_TYPE_BIT_POS);
    debug_assert!(result <= BreakProperty::Tb as usize);
    BreakProperty::ALL
        .get(result)
        .copied()
        .unwrap_or(BreakProperty::Op)
}

/// `pdfium::unicode::GetBidiClass`: the bidirectional class of `wch`;
/// [`BidiClass::On`] outside the Basic Multilingual Plane.
pub fn get_bidi_class(wch: char) -> BidiClass {
    bidi_class_of(u32::from(wch))
}

/// `pdfium::unicode::GetCharType`: the character type of `wch`;
/// [`CharType::Unknown`] outside the Basic Multilingual Plane.
pub fn get_char_type(wch: char) -> CharType {
    char_type_of(u32::from(wch))
}

/// `pdfium::unicode::GetBreakProperty`: the line break property of `wch`;
/// [`BreakProperty::Op`] outside the Basic Multilingual Plane.
pub fn get_break_property(wch: char) -> BreakProperty {
    break_property_of(u32::from(wch))
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/fx_unicode_unittest.cpp

    use super::*;
    use crate::cxx_reference::{Fnv, reference};
    use crate::unicode_data::{
        BIDI_MIRROR_CHECKSUM, EXTENDED_TEXT_LAYOUT_CHECKSUM, TEXT_LAYOUT_CHECKSUM,
    };

    #[test]
    fn get_mirror_char_supplementary() {
        assert_eq!('\u{10000}', get_mirror_char('\u{10000}'));
        assert_eq!('🎨', get_mirror_char('🎨'));
    }

    // The rest checks the data against PDFium's.

    // The format of the values of PDFium's two tables.
    const MIRROR_BIT_POS: u32 = 5;
    const MIRROR_MAX: u16 = (1 << 9) - 1;
    const XFA_CHAR_TYPE_BIT_POS: u32 = 6;

    /// The entry of `kTextLayoutCodeProperties` for a character, rebuilt from
    /// the compact table.
    fn text_layout_code_property(wch: u32) -> u16 {
        let mirror = get_mirror_index(wch).map_or(MIRROR_MAX, |idx| {
            assert!(idx < BIDI_MIRROR.len(), "mirror index of U+{wch:04X}");
            u16::try_from(idx).unwrap()
        });
        (mirror << MIRROR_BIT_POS) | bidi_class_of(wch) as u16
    }

    /// The entry of `kExtendedTextLayoutCodeProperties` for a character,
    /// rebuilt from the compact table.
    fn extended_text_layout_code_property(wch: u32) -> u16 {
        ((char_type_of(wch) as u16) << XFA_CHAR_TYPE_BIT_POS) | break_property_of(wch) as u16
    }

    fn scalar_values() -> impl Iterator<Item = char> {
        (0..=0x10_ffff).filter_map(char::from_u32)
    }

    #[test]
    fn enumerators_are_in_order() {
        for (i, v) in BidiClass::ALL.iter().enumerate() {
            assert_eq!(i, *v as usize);
        }
        for (i, v) in BreakProperty::ALL.iter().enumerate() {
            assert_eq!(i, *v as usize);
        }
        for (i, v) in CharType::ALL.iter().enumerate() {
            assert_eq!(i, *v as usize);
        }
        assert_eq!(BidiClass::On, BidiClass::N);
        assert!(BidiClass::L < BidiClass::R && BidiClass::Lre < BidiClass::Pdf);
    }

    #[test]
    fn table_matches_generator_checksums() {
        // Every one of the 65536 entries, as PDFium's tables have it.
        assert_eq!(0x10000, PROPERTY_COUNT);
        let count = u32::try_from(PROPERTY_COUNT).unwrap();
        assert_eq!(
            TEXT_LAYOUT_CHECKSUM,
            Fnv::of_words((0..count).map(text_layout_code_property))
        );
        assert_eq!(
            EXTENDED_TEXT_LAYOUT_CHECKSUM,
            Fnv::of_words((0..count).map(extended_text_layout_code_property))
        );
        assert_eq!(BIDI_MIRROR_CHECKSUM, Fnv::of_words(BIDI_MIRROR));

        // Nothing beyond the table.
        assert_eq!(None, get_unicode_properties(count));
        assert_eq!(None, get_mirror_index(count));
        assert_eq!(None, get_unicode_properties(u32::MAX));
    }

    #[test]
    fn compact_table_is_well_formed() {
        assert_eq!(PROPERTY_COUNT, PROPERTY_INDEX.len() << BLOCK_BITS);
        assert_eq!(0, PROPERTY_BLOCKS.len() & BLOCK_MASK as usize);
        let blocks = PROPERTY_BLOCKS.len() >> BLOCK_BITS;
        assert!(PROPERTY_INDEX.iter().all(|&b| usize::from(b) < blocks));
        assert!(
            PROPERTY_BLOCKS
                .iter()
                .all(|&v| usize::from(v) < PROPERTY_VALUES.len())
        );
        for &value in &PROPERTY_VALUES {
            assert!(usize::from(value & BIDI_CLASS_BIT_MASK) < BidiClass::ALL.len());
            assert!(
                usize::from((value & CHAR_TYPE_BIT_MASK) >> CHAR_TYPE_BIT_POS)
                    < CharType::ALL.len()
            );
            assert!(usize::from(value >> BREAK_TYPE_BIT_POS) < BreakProperty::ALL.len());
        }
        assert!(MIRRORED.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(MIRRORED.len(), MIRROR_INDEX.len());
        assert!(
            MIRROR_INDEX
                .iter()
                .all(|&idx| usize::from(idx) < BIDI_MIRROR.len())
        );
        // A mirror character is a character.
        assert!(
            BIDI_MIRROR
                .iter()
                .all(|&v| char::from_u32(u32::from(v)).is_some())
        );
    }

    #[test]
    fn matches_cxx_reference() {
        let count = u32::try_from(PROPERTY_COUNT).unwrap();
        let tables = [
            format!(
                "table kTextLayoutCodeProperties {} {:016x}",
                PROPERTY_COUNT,
                Fnv::of_words((0..count).map(text_layout_code_property))
            ),
            format!(
                "table kExtendedTextLayoutCodeProperties {} {:016x}",
                PROPERTY_COUNT,
                Fnv::of_words((0..count).map(extended_text_layout_code_property))
            ),
            format!(
                "table kFXTextLayoutBidiMirror {} {:016x}",
                BIDI_MIRROR.len(),
                Fnv::of_words(BIDI_MIRROR)
            ),
        ];
        assert_eq!(reference("table"), tables);

        fn function(name: &str, value: impl Fn(&mut Fnv, char)) -> String {
            let mut fnv = Fnv::new();
            let mut count = 0;
            for c in scalar_values() {
                value(&mut fnv, c);
                count += 1;
            }
            format!("function {name} {count} {:016x}", fnv.0)
        }
        let functions = [
            function("GetBidiClass", |fnv, c| fnv.byte(get_bidi_class(c) as u8)),
            function("GetMirrorChar", |fnv, c| {
                fnv.dword(u32::from(get_mirror_char(c)))
            }),
            function("GetCharType", |fnv, c| fnv.byte(get_char_type(c) as u8)),
            function("GetBreakProperty", |fnv, c| {
                fnv.byte(get_break_property(c) as u8)
            }),
        ];
        assert_eq!(reference("function"), functions);
    }

    #[test]
    fn known_characters() {
        // Entries of fx_ucddata.inc, read by eye.
        assert_eq!(BidiClass::Bn, get_bidi_class('\0'));
        assert_eq!(CharType::Control, get_char_type('\0'));
        assert_eq!(BreakProperty::Cm, get_break_property('\0'));

        assert_eq!(BidiClass::S, get_bidi_class('\t'));
        assert_eq!(CharType::Tab, get_char_type('\t'));
        assert_eq!(BreakProperty::Tb, get_break_property('\t'));

        assert_eq!(BidiClass::B, get_bidi_class('\n'));
        assert_eq!(BreakProperty::Lf, get_break_property('\n'));
        assert_eq!(BreakProperty::Cr, get_break_property('\r'));

        assert_eq!(BidiClass::Ws, get_bidi_class(' '));
        assert_eq!(BidiClass::L, get_bidi_class('A'));
        assert_eq!(BidiClass::En, get_bidi_class('0'));
        assert_eq!(BidiClass::Cs, get_bidi_class('.'));
        assert_eq!(BidiClass::R, get_bidi_class('\u{5d0}'));
        assert_eq!(BidiClass::Al, get_bidi_class('\u{627}'));
        assert_eq!(BidiClass::An, get_bidi_class('\u{660}'));
        assert_eq!(BidiClass::Nsm, get_bidi_class('\u{300}'));

        assert_eq!(BidiClass::On, get_bidi_class('\u{fffd}'));
        assert_eq!(CharType::Normal, get_char_type('\u{fffd}'));
        assert_eq!(BreakProperty::Ai, get_break_property('\u{fffd}'));
        assert_eq!(BidiClass::Bn, get_bidi_class('\u{ffff}'));
        assert_eq!(BreakProperty::None, get_break_property('\u{ffff}'));

        // Outside the table.
        assert_eq!(BidiClass::On, get_bidi_class('\u{10000}'));
        assert_eq!(CharType::Unknown, get_char_type('\u{10000}'));
        assert_eq!(BreakProperty::Op, get_break_property('\u{10000}'));
        assert_eq!(BidiClass::On, get_bidi_class('\u{10ffff}'));

        // The surrogates have entries too.
        assert_eq!(BreakProperty::Sg, break_property_of(0xd800));
        assert_eq!(CharType::Normal, char_type_of(0xd800));
        assert_eq!(BreakProperty::None, break_property_of(0xdfff));
        assert_eq!(CharType::Unknown, char_type_of(0xdfff));
    }

    #[test]
    fn known_mirror_characters() {
        assert_eq!(')', get_mirror_char('('));
        assert_eq!('(', get_mirror_char(')'));
        assert_eq!('>', get_mirror_char('<'));
        assert_eq!('<', get_mirror_char('>'));
        assert_eq!(']', get_mirror_char('['));
        assert_eq!('}', get_mirror_char('{'));
        assert_eq!('\u{bb}', get_mirror_char('\u{ab}'));
        assert_eq!('\u{ff62}', get_mirror_char('\u{ff63}'));
        assert_eq!('A', get_mirror_char('A'));
        assert_eq!('\0', get_mirror_char('\0'));
        assert_eq!('\u{ffff}', get_mirror_char('\u{ffff}'));

        // Characters with a mirror index, counted from the table, and each of
        // them changes.
        let mirrored: Vec<char> = scalar_values()
            .filter(|&c| get_mirror_char(c) != c)
            .collect();
        assert_eq!(MIRRORED.len(), mirrored.len());
    }
}
