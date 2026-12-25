// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/fx_extension.cpp, fx_extension.h

//! Character classification and conversion helpers.
//!
//! PDFium gets the Unicode functions here from ICU (`u_tolower`, `u_isalpha`
//! and so on). This port has no ICU: case mapping uses Rust's Unicode tables
//! and the letter and digit categories come from `category_data.rs`. Both
//! follow the Unicode version they were built from, as ICU's do.
//!
//! Left out: `FXSYS_iswlower` and `FXSYS_iswupper` (not used by the reader),
//! and the time functions (`FXSYS_time`, `FXSYS_localtime`,
//! `FXSYS_SetTimeFunction`, `FXSYS_TimeZoneOffsetInMinutes`).

use crate::category_data::{DECIMAL_DIGIT_RANGES, LETTER_RANGES};
use crate::fast_float;
use crate::utf16::SurrogatePair;

/// `FX_INVALID_OFFSET`
pub const FX_INVALID_OFFSET: u32 = u32::MAX;

/// `FX_IsOdd`
#[inline]
pub const fn fx_is_odd(a: i32) -> bool {
    a & 1 != 0
}

/// `FXSYS_wcstof`: parses a float after leading spaces. A leading plus sign
/// is allowed. Returns the value, which is 0 when nothing could be parsed, and
/// the number of characters used (`pUsedLen`).
pub fn fxsys_wcstof(str: &str) -> (f32, usize) {
    // Only ASCII characters can be part of the number, and those are single
    // bytes in UTF-8, so the byte count is the character count.
    let bytes = str.as_bytes();
    let start = bytes.iter().take_while(|&&c| c == b' ').count();
    let result = fast_float::from_chars::<f32>(&bytes[start..], true);
    (result.value.unwrap_or(0.0), start + result.len)
}

/// `FXSYS_towlower` (`u_tolower`): the simple (one to one) lower case mapping.
pub fn fxsys_towlower(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        // The only character whose full mapping is longer: U+0130 LATIN
        // CAPITAL LETTER I WITH DOT ABOVE, with the simple mapping U+0069.
        _ if c == '\u{130}' => 'i',
        _ => c,
    }
}

/// `FXSYS_towupper` (`u_toupper`): the simple (one to one) upper case mapping.
pub fn fxsys_towupper(c: char) -> char {
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(u), None) => u,
        // The full mapping is several characters. UnicodeData.txt has a
        // simple mapping only for these (Greek letters with ypogegrammeni,
        // which map to their title case forms); the others stay as they are.
        _ => match c as u32 {
            cp @ (0x1F80..=0x1F87 | 0x1F90..=0x1F97 | 0x1FA0..=0x1FA7) => {
                char::from_u32(cp + 8).unwrap_or(c)
            }
            0x1FB3 => '\u{1FBC}',
            0x1FC3 => '\u{1FCC}',
            0x1FF3 => '\u{1FFC}',
            _ => c,
        },
    }
}

/// `FXSYS_IsLowerASCII`
#[inline]
pub fn fxsys_is_lower_ascii(c: impl Into<u32>) -> bool {
    let c = c.into();
    c >= 'a' as u32 && c <= 'z' as u32
}

/// `FXSYS_IsUpperASCII`
#[inline]
pub fn fxsys_is_upper_ascii(c: impl Into<u32>) -> bool {
    let c = c.into();
    c >= 'A' as u32 && c <= 'Z' as u32
}

/// `FXSYS_ToLowerASCII`
#[inline]
pub const fn fxsys_to_lower_ascii(c: u8) -> u8 {
    c.to_ascii_lowercase()
}

/// `FXSYS_ToUpperASCII`
#[inline]
pub const fn fxsys_to_upper_ascii(c: u8) -> u8 {
    c.to_ascii_uppercase()
}

fn in_ranges(ranges: &[(u32, u32)], c: char) -> bool {
    let cp = c as u32;
    ranges
        .binary_search_by(|&(lo, hi)| {
            if cp < lo {
                std::cmp::Ordering::Greater
            } else if cp > hi {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// `FXSYS_iswalpha` (`u_isalpha`): whether the character is a letter (general
/// category L).
pub fn fxsys_iswalpha(c: char) -> bool {
    in_ranges(&LETTER_RANGES, c)
}

/// `FXSYS_iswalnum` (`u_isalnum`): whether the character is a letter or a
/// decimal digit (general categories L and Nd).
pub fn fxsys_iswalnum(c: char) -> bool {
    in_ranges(&LETTER_RANGES, c) || in_ranges(&DECIMAL_DIGIT_RANGES, c)
}

/// `FXSYS_iswspace` (`u_isspace`): the separators (general category Z) and
/// the controls U+0009..U+000D, U+001C..U+001F and U+0085.
pub fn fxsys_iswspace(c: char) -> bool {
    matches!(
        c as u32,
        0x09..=0x0D
            | 0x1C..=0x1F
            | 0x85
            | 0x20
            | 0xA0
            | 0x1680
            | 0x2000..=0x200A
            | 0x2028
            | 0x2029
            | 0x202F
            | 0x205F
            | 0x3000
    )
}

/// `FXSYS_IsOctalDigit`
#[inline]
pub const fn fxsys_is_octal_digit(c: u8) -> bool {
    c >= b'0' && c <= b'7'
}

/// `FXSYS_IsHexDigit`
#[inline]
pub const fn fxsys_is_hex_digit(c: u8) -> bool {
    c.is_ascii_hexdigit()
}

/// `FXSYS_IsWideHexDigit`
#[inline]
pub const fn fxsys_is_wide_hex_digit(c: char) -> bool {
    c.is_ascii_hexdigit()
}

/// `FXSYS_HexCharToInt`: the value of a hex digit, or 0 for any other byte.
#[inline]
pub const fn fxsys_hex_char_to_int(c: u8) -> i32 {
    if !fxsys_is_hex_digit(c) {
        return 0;
    }
    let upchar = fxsys_to_upper_ascii(c);
    if upchar > b'9' {
        (upchar - b'A') as i32 + 10
    } else {
        (upchar - b'0') as i32
    }
}

/// `FXSYS_WideHexCharToInt`
#[inline]
pub const fn fxsys_wide_hex_char_to_int(c: char) -> i32 {
    if !fxsys_is_wide_hex_digit(c) {
        return 0;
    }
    fxsys_hex_char_to_int(c as u8)
}

/// `FXSYS_IsDecimalDigit`: whether the character is one of the ASCII digits.
/// Takes a byte or a `char`, for the `char` and `wchar_t` overloads.
#[inline]
pub fn fxsys_is_decimal_digit(c: impl Into<u32>) -> bool {
    let c = c.into();
    c >= '0' as u32 && c <= '9' as u32
}

/// `FXSYS_DecimalCharToInt`: the value of an ASCII digit, or 0 for any other
/// character.
#[inline]
pub fn fxsys_decimal_char_to_int(c: impl Into<u32>) -> i32 {
    let c = c.into();
    if fxsys_is_decimal_digit(c) {
        (c - '0' as u32) as i32
    } else {
        0
    }
}

/// `FXSYS_IntToTwoHexChars`: upper case.
#[inline]
pub const fn fxsys_int_to_two_hex_chars(n: u8) -> [u8; 2] {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    [HEX[(n / 16) as usize], HEX[(n % 16) as usize]]
}

/// `FXSYS_IntToFourHexChars`: upper case.
#[inline]
pub const fn fxsys_int_to_four_hex_chars(n: u16) -> [u8; 4] {
    let hi = fxsys_int_to_two_hex_chars((n / 256) as u8);
    let lo = fxsys_int_to_two_hex_chars((n % 256) as u8);
    [hi[0], hi[1], lo[0], lo[1]]
}

/// `FXSYS_ToUTF16BE`: the UTF-16BE encoding of a code point as 4 or 8 upper
/// case hex digits. The caller passes a Unicode scalar value, as in PDFium,
/// where anything else fails a `DCHECK`.
pub fn fxsys_to_utf16be(unicode: u32) -> String {
    let four = |n: u16| fxsys_int_to_four_hex_chars(n).map(|b| b as char);
    if unicode <= 0xFFFF {
        return four(unicode as u16).iter().collect();
    }
    let surrogate_pair = SurrogatePair::from_code_point(unicode);
    four(surrogate_pair.high())
        .iter()
        .chain(four(surrogate_pair.low()).iter())
        .collect()
}

/// `FXSYS_SafeEQ`: equality over floats where all NaNs are equal to each
/// other.
#[allow(clippy::eq_op)]
pub fn fxsys_safe_eq<T: PartialOrd + Copy>(lhs: T, rhs: T) -> bool {
    let lhs_nan = lhs != lhs;
    let rhs_nan = rhs != rhs;
    (lhs_nan && rhs_nan) || (!lhs_nan && !rhs_nan && lhs == rhs)
}

/// `FXSYS_SafeLT`: a strict order over floats where all NaNs are equal to
/// each other and greater than infinity.
#[allow(clippy::eq_op)]
pub fn fxsys_safe_lt<T: PartialOrd + Copy>(lhs: T, rhs: T) -> bool {
    let lhs_nan = lhs != lhs;
    let rhs_nan = rhs != rhs;
    if lhs_nan && rhs_nan {
        return false;
    }
    if lhs_nan || rhs_nan {
        return !lhs_nan & rhs_nan;
    }
    lhs < rhs
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/fx_extension_unittest.cpp

    use super::*;
    use crate::test_support::assert_float_eq;

    const _: () = {
        assert!(fxsys_to_lower_ascii(b'A') == b'a');
        assert!(fxsys_to_lower_ascii(b'a') == b'a');
        assert!(fxsys_to_upper_ascii(b'a') == b'A');
        assert!(fxsys_to_upper_ascii(b'A') == b'A');
        assert!(fxsys_is_octal_digit(b'7'));
        assert!(!fxsys_is_octal_digit(b'8'));
        assert!(fxsys_hex_char_to_int(b'a') == 10);
        assert!(fxsys_wide_hex_char_to_int('a') == 10);
    };

    #[test]
    fn fxsys_is_lower_ascii_test() {
        assert!(fxsys_is_lower_ascii(b'a'));
        assert!(fxsys_is_lower_ascii('a'));
        assert!(fxsys_is_lower_ascii(b'b'));
        assert!(fxsys_is_lower_ascii('b'));
        assert!(fxsys_is_lower_ascii(b'y'));
        assert!(fxsys_is_lower_ascii('y'));
        assert!(fxsys_is_lower_ascii(b'z'));
        assert!(fxsys_is_lower_ascii('z'));
        assert!(!fxsys_is_lower_ascii(b'`'));
        assert!(!fxsys_is_lower_ascii('`'));
        assert!(!fxsys_is_lower_ascii(b'{'));
        assert!(!fxsys_is_lower_ascii('{'));
        assert!(!fxsys_is_lower_ascii(b'Z'));
        assert!(!fxsys_is_lower_ascii('Z'));
        assert!(!fxsys_is_lower_ascii(b'7'));
        assert!(!fxsys_is_lower_ascii('7'));
        assert!(!fxsys_is_lower_ascii(0xb2_u8));
        assert!(!fxsys_is_lower_ascii('\u{b2}'));
    }

    #[test]
    fn fxsys_is_upper_ascii_test() {
        assert!(fxsys_is_upper_ascii(b'A'));
        assert!(fxsys_is_upper_ascii('A'));
        assert!(fxsys_is_upper_ascii(b'B'));
        assert!(fxsys_is_upper_ascii('B'));
        assert!(fxsys_is_upper_ascii(b'Y'));
        assert!(fxsys_is_upper_ascii('Y'));
        assert!(fxsys_is_upper_ascii(b'Z'));
        assert!(fxsys_is_upper_ascii('Z'));
        assert!(!fxsys_is_upper_ascii(b'@'));
        assert!(!fxsys_is_upper_ascii('@'));
        assert!(!fxsys_is_upper_ascii(b'['));
        assert!(!fxsys_is_upper_ascii('['));
        assert!(!fxsys_is_upper_ascii(b'z'));
        assert!(!fxsys_is_upper_ascii('z'));
        assert!(!fxsys_is_upper_ascii(b'7'));
        assert!(!fxsys_is_upper_ascii('7'));
        assert!(!fxsys_is_upper_ascii(0xb2_u8));
        assert!(!fxsys_is_upper_ascii('\u{b2}'));
    }

    #[test]
    fn fxsys_hex_char_to_int_test() {
        assert_eq!(10, fxsys_hex_char_to_int(b'a'));
        assert_eq!(10, fxsys_hex_char_to_int(b'A'));
        assert_eq!(7, fxsys_hex_char_to_int(b'7'));
        assert_eq!(0, fxsys_hex_char_to_int(b'i'));
    }

    #[test]
    fn fxsys_decimal_char_to_int_test() {
        assert_eq!(7, fxsys_decimal_char_to_int(b'7'));
        assert_eq!(0, fxsys_decimal_char_to_int(b'a'));
        assert_eq!(7, fxsys_decimal_char_to_int('7'));
        assert_eq!(0, fxsys_decimal_char_to_int('a'));
        assert_eq!(0, fxsys_decimal_char_to_int(0xb2_u8));
        assert_eq!(0, fxsys_decimal_char_to_int('\u{b2}'));
    }

    #[test]
    fn fxsys_is_decimal_digit_test() {
        assert!(fxsys_is_decimal_digit(b'7'));
        assert!(fxsys_is_decimal_digit('7'));
        assert!(!fxsys_is_decimal_digit(b'a'));
        assert!(!fxsys_is_decimal_digit('a'));
        assert!(!fxsys_is_decimal_digit(0xb2_u8));
        assert!(!fxsys_is_decimal_digit('\u{b2}'));
    }

    #[test]
    fn fxsys_int_to_two_hex_chars_test() {
        assert_eq!(*b"00", fxsys_int_to_two_hex_chars(0x0));
        assert_eq!(*b"09", fxsys_int_to_two_hex_chars(0x9));
        assert_eq!(*b"0A", fxsys_int_to_two_hex_chars(0xA));
        assert_eq!(*b"8C", fxsys_int_to_two_hex_chars(0x8C));
        assert_eq!(*b"BE", fxsys_int_to_two_hex_chars(0xBE));
        assert_eq!(*b"D0", fxsys_int_to_two_hex_chars(0xD0));
        assert_eq!(*b"FF", fxsys_int_to_two_hex_chars(0xFF));
    }

    #[test]
    fn fxsys_int_to_four_hex_chars_test() {
        assert_eq!(*b"0000", fxsys_int_to_four_hex_chars(0x0));
        assert_eq!(*b"0A23", fxsys_int_to_four_hex_chars(0xA23));
        assert_eq!(*b"B701", fxsys_int_to_four_hex_chars(0xB701));
        assert_eq!(*b"FFFF", fxsys_int_to_four_hex_chars(0xFFFF));
    }

    #[test]
    fn fxsys_to_utf16be_test() {
        // Test U+0000 to U+D7FF and U+E000 to U+FFFF
        assert_eq!("0000", fxsys_to_utf16be(0x0));
        assert_eq!("D7FF", fxsys_to_utf16be(0xD7FF));
        assert_eq!("E000", fxsys_to_utf16be(0xE000));
        assert_eq!("FFFF", fxsys_to_utf16be(0xFFFF));

        // Test U+10000 to U+10FFFF
        assert_eq!("D800DC00", fxsys_to_utf16be(0x10000));
        assert_eq!("DBFFDFFF", fxsys_to_utf16be(0x10FFFF));
        assert_eq!("D840DC3E", fxsys_to_utf16be(0x2003E));
    }

    #[test]
    fn fxsys_wcstof_test() {
        let check = |expected: f32, expected_len: usize, input: &str| {
            let (value, used_len) = fxsys_wcstof(input);
            assert_float_eq(expected, value);
            assert_eq!(expected_len, used_len, "{input:?}");
        };
        check(-12.0, 3, "-12");
        check(12.0, 3, "+12");
        check(123.0, 4, " 123");
        check(123.0, 4, " 123 ");
        check(1.0, 2, " 1 2 3 ");
        check(1.5362, 6, "1.5362");
        check(1.0, 1, "1 .5362");
        check(1.0, 2, "1. 5362");
        check(1.5, 3, "1.5.3.6.2");
        check(0.875, 5, "0.875");
        check(5.56e-2, 7, "5.56e-2");
        check(1.234e10, 8, "1.234E10");

        let (value, used_len) = fxsys_wcstof("1.234E100000000000000");
        assert!(value.is_infinite());
        assert_eq!(21, used_len);

        check(0.0, 10, "1.234E-128");
        check(123456789.012345678, 19, "123456789.012345678");
        check(99999999999999999.0, 17, "99999999999999999");

        // For https://crbug.com/40643648
        assert_float_eq(0.0, fxsys_wcstof("e76").0);

        // Overflow to infinity.
        let (value, used_len) = fxsys_wcstof(&"8".repeat(130));
        assert!(value.is_infinite());
        assert_eq!(130, used_len);

        let (value, used_len) = fxsys_wcstof(&format!("-{}", "8".repeat(130)));
        assert!(value.is_infinite());
        assert_eq!(131, used_len);
    }

    #[test]
    fn fxsys_safe_ops() {
        let ascending = [
            f32::MIN_POSITIVE,
            1.0,
            2.0,
            f32::MAX,
            f32::INFINITY,
            f32::NAN,
        ];
        for (i, &a) in ascending.iter().enumerate() {
            for (j, &b) in ascending.iter().enumerate() {
                assert_eq!(i == j, fxsys_safe_eq(a, b), " at {i} {j}");
                assert_eq!(i < j, fxsys_safe_lt(a, b), " at {i} {j}");
            }
        }
    }

    // Not in PDFium: the ICU functions it wraps.
    #[test]
    fn case_mapping_is_simple() {
        assert_eq!('a', fxsys_towlower('A'));
        assert_eq!('A', fxsys_towupper('a'));
        assert_eq!('\u{e9}', fxsys_towlower('\u{c9}'));
        assert_eq!('i', fxsys_towlower('\u{130}'));
        assert_eq!('\u{df}', fxsys_towupper('\u{df}'));
        assert_eq!('\u{1F88}', fxsys_towupper('\u{1F80}'));
        assert_eq!('\u{1F88}', fxsys_towupper('\u{1F88}'));
        assert_eq!('\u{1F80}', fxsys_towlower('\u{1F88}'));
        assert_eq!('\u{1FBC}', fxsys_towupper('\u{1FB3}'));
        assert_eq!('\u{FB00}', fxsys_towupper('\u{FB00}'));
        // Every character with a longer full lower case mapping is handled.
        for c in (0..=0x10FFFF_u32).filter_map(char::from_u32) {
            if c.to_lowercase().count() > 1 {
                assert_eq!('\u{130}', c);
            }
        }
    }

    #[test]
    fn character_classes() {
        assert!(fxsys_iswalpha('a'));
        assert!(fxsys_iswalpha('\u{e9}'));
        assert!(fxsys_iswalpha('\u{4e2d}'));
        assert!(!fxsys_iswalpha('1'));
        assert!(!fxsys_iswalpha('_'));
        // A combining mark and a letter number are alphabetic but not letters.
        assert!(!fxsys_iswalpha('\u{301}'));
        assert!(!fxsys_iswalpha('\u{2160}'));
        assert!(fxsys_iswalnum('1'));
        assert!(fxsys_iswalnum('\u{661}'));
        assert!(fxsys_iswalnum('z'));
        assert!(!fxsys_iswalnum('\u{b2}'));
        assert!(!fxsys_iswalnum('-'));
        assert!(fxsys_iswspace(' '));
        assert!(fxsys_iswspace('\n'));
        assert!(fxsys_iswspace('\u{a0}'));
        assert!(fxsys_iswspace('\u{3000}'));
        assert!(!fxsys_iswspace('\u{200b}'));
        assert!(!fxsys_iswspace('a'));
    }
}
