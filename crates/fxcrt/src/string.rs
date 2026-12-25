// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/fx_string.cpp, fx_string.h

//! Conversions between strings and numbers, and between the string types.
//!
//! PDFium overloads each function for byte and wide strings. Here the byte
//! string form takes `&[u8]` and has the C++ name; the wide string form takes
//! `&str` and has the prefix `wide_`.

use crate::bytestring::ByteString;
use crate::fast_float;
use crate::system::fxsys_atoi;

/// `FXBSTR_ID`: four bytes as a big-endian number.
#[inline]
pub const fn fxbstr_id(c1: u8, c2: u8, c3: u8, c4: u8) -> u32 {
    (c1 as u32) << 24 | (c2 as u32) << 16 | (c3 as u32) << 8 | c4 as u32
}

/// `FX_UTF8Encode`: the string in UTF-8. PDFium drops code points above
/// U+10FFFF and encodes a lone surrogate as three bytes; a `str` has neither.
pub fn fx_utf8_encode(ws_str: &str) -> ByteString {
    ByteString::from(ws_str)
}

/// `FX_UTF16Encode`: the string as UTF-16 code units.
pub fn fx_utf16_encode(ws_str: &str) -> Vec<u16> {
    ws_str.encode_utf16().collect()
}

/// `ParseLeadingChars`: skips leading spaces, plus signs and minus signs,
/// except for a minus sign directly in front of what follows.
fn parse_leading_chars(str: &[u8]) -> &[u8] {
    // Skip leading whitespaces, plus signs, and minus signs.
    let mut start = str
        .iter()
        .take_while(|&&c| c == b' ' || c == b'+' || c == b'-')
        .count();

    // Only use the minus sign directly in front of numbers.
    if start > 0 && str[start - 1] == b'-' {
        start -= 1;
    }
    &str[start..]
}

/// `StringToInt(ByteStringView)`: the integer at the start of the string,
/// after any spaces and signs. Out of range values clamp to `i32::MIN` and
/// `i32::MAX`; a string without a number gives 0.
pub fn string_to_int(str: &[u8]) -> i32 {
    // What follows `ParseLeadingChars` in `StringToIntImpl` is `FXSYS_atoi`.
    fxsys_atoi(parse_leading_chars(str))
}

/// `StringToInt(WideStringView)`
pub fn wide_string_to_int(ws_str: &str) -> i32 {
    // Only ASCII characters take part, and in UTF-8 no byte of another
    // character is an ASCII byte.
    string_to_int(ws_str.as_bytes())
}

/// `StringToFloatImpl`
fn string_to_float_impl<T: fast_float::Float + Default>(strc: &[u8]) -> T {
    let strc = parse_leading_chars(strc);
    if strc.is_empty() {
        return T::default();
    }

    // Return 0 for parsing errors. Some examples of errors are an empty
    // string and a string that cannot be converted to `T`. A value that is
    // out of range is not an error: it is an infinity or a zero.
    fast_float::from_chars::<T>(strc, false)
        .value
        .unwrap_or_default()
}

/// `StringToFloat(ByteStringView)`: the number at the start of the string,
/// after any spaces and signs, correctly rounded. A string without a number
/// gives 0, a number that is too large an infinity. As fast_float does, it
/// also reads "inf", "infinity" and "nan".
pub fn string_to_float(strc: &[u8]) -> f32 {
    string_to_float_impl::<f32>(strc)
}

/// `StringToFloat(WideStringView)`
pub fn wide_string_to_float(ws_str: &str) -> f32 {
    string_to_float_impl::<f32>(ws_str.as_bytes())
}

/// `StringToDouble(ByteStringView)`: see [`string_to_float`].
pub fn string_to_double(strc: &[u8]) -> f64 {
    string_to_float_impl::<f64>(strc)
}

/// `StringToDouble(WideStringView)`
pub fn wide_string_to_double(ws_str: &str) -> f64 {
    string_to_float_impl::<f64>(ws_str.as_bytes())
}

/// `fxcrt::Split` for `ByteString` and `ByteStringView`: the parts between
/// the bytes `ch`. There is always at least one part, which may be empty.
pub fn split(that: &[u8], ch: u8) -> Vec<&[u8]> {
    that.split(|&c| c == ch).collect()
}

/// `fxcrt::Split` for `WideString` and `WideStringView`.
pub fn wide_split(that: &str, ch: char) -> Vec<&str> {
    that.split(ch).collect()
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/fx_string_unittest.cpp

    #![allow(clippy::excessive_precision)]

    use super::*;
    use crate::test_support::{assert_double_eq, assert_float_eq};

    const _: () = {
        assert!(fxbstr_id(b'a', b'b', b'c', b'd') == 0x61626364);
        assert!(fxbstr_id(0xff, 0, 0, 1) == 0xff000001);
    };

    #[test]
    fn fxstring_fx_utf8_encode() {
        assert_eq!("", fx_utf8_encode(""));
        assert_eq!(
            "x\u{80}\u{ff}\u{d7ff}\u{e000}\u{ff2c}\u{ffff}y",
            fx_utf8_encode("x\u{80}\u{ff}\u{d7ff}\u{e000}\u{ff2c}\u{ffff}y")
        );
        assert_eq!(
            b"x\xc2\x80\xc3\xbf\xed\x9f\xbf\xee\x80\x80\xef\xbc\xac\xef\xbf\xbfy",
            fx_utf8_encode("x\u{80}\u{ff}\u{d7ff}\u{e000}\u{ff2c}\u{ffff}y").as_bytes()
        );
    }

    #[test]
    fn fxstring_fx_utf8_encode_supplementary() {
        assert_eq!(
            "\u{10000}🎨\u{10ffff}",
            fx_utf8_encode("\u{10000}\u{1f3a8}\u{10ffff}")
        );
        assert_eq!(
            b"\xf0\x90\x80\x80\xf0\x9f\x8e\xa8\xf4\x8f\xbf\xbf",
            fx_utf8_encode("\u{10000}\u{1f3a8}\u{10ffff}").as_bytes()
        );
    }

    // `FXUTF8EncodeSurrogateErrorRecovery` is for 16-bit `wchar_t` only.

    // Not in PDFium.
    #[test]
    fn fxstring_fx_utf16_encode() {
        assert_eq!(Vec::<u16>::new(), fx_utf16_encode(""));
        assert_eq!(
            vec![0x61, 0x20ac, 0xd83c, 0xdfa8, 0x62],
            fx_utf16_encode("a\u{20ac}\u{1f3a8}b")
        );
    }

    #[test]
    fn fxstring_byte_string_to_int() {
        assert_eq!(0, string_to_int(b""));
        assert_eq!(0, string_to_int(b"0"));
        assert_eq!(-1, string_to_int(b"-1"));
        assert_eq!(2345, string_to_int(b"+2345"));
        assert_eq!(2345, string_to_int(b"2345"));
        assert_eq!(-2147483647, string_to_int(b"-2147483647"));
        // The max value.
        assert_eq!(2147483647, string_to_int(b"2147483647"));
        // The min value.
        assert_eq!(-2147483647 - 1, string_to_int(b"-2147483648"));

        // Out of range values.
        assert_eq!(2147483647, string_to_int(b"2147483623423412348"));
        assert_eq!(2147483647, string_to_int(b"2147483648"));
        assert_eq!(-2147483647 - 1, string_to_int(b"-2147483652"));

        // Other edge cases.
        assert_eq!(0, string_to_int(b"-"));
        assert_eq!(0, string_to_int(b"c--"));
        assert_eq!(0, string_to_int(b"--i"));
        assert_eq!(0, string_to_int(b"+"));
        assert_eq!(0, string_to_int(b"c++"));
        assert_eq!(0, string_to_int(b"++i"));
        assert_eq!(1, string_to_int(b"1beef"));
        assert_eq!(0, string_to_int(b"beef1"));
        assert_eq!(0, string_to_int(b"b33f"));
        assert_eq!(33, string_to_int(b"33f"));

        assert_eq!(-100, string_to_int(b"--100"));
        assert_eq!(-100, string_to_int(b"+-100"));
        assert_eq!(100, string_to_int(b"++100"));
    }

    #[test]
    fn fxstring_wide_string_to_int() {
        assert_eq!(0, wide_string_to_int(""));
        assert_eq!(0, wide_string_to_int("0"));
        assert_eq!(-1, wide_string_to_int("-1"));
        assert_eq!(2345, wide_string_to_int("2345"));
        assert_eq!(2345, wide_string_to_int("+2345"));
        assert_eq!(-2147483647, wide_string_to_int("-2147483647"));
        // The max value.
        assert_eq!(2147483647, wide_string_to_int("2147483647"));
        // The min value.
        assert_eq!(-2147483647 - 1, wide_string_to_int("-2147483648"));

        // Out of range values.
        assert_eq!(2147483647, wide_string_to_int("2147483623423412348"));
        assert_eq!(2147483647, wide_string_to_int("2147483648"));
        assert_eq!(-2147483647 - 1, wide_string_to_int("-2147483652"));

        // Other edge cases.
        assert_eq!(0, wide_string_to_int("-"));
        assert_eq!(0, wide_string_to_int("c--"));
        assert_eq!(0, wide_string_to_int("--i"));
        assert_eq!(0, wide_string_to_int("+"));
        assert_eq!(0, wide_string_to_int("c++"));
        assert_eq!(0, wide_string_to_int("++i"));
        assert_eq!(1, wide_string_to_int("1beef"));
        assert_eq!(0, wide_string_to_int("beef1"));
        assert_eq!(0, wide_string_to_int("b33f"));
        assert_eq!(33, wide_string_to_int("33f"));

        assert_eq!(-100, wide_string_to_int("--100"));
        assert_eq!(-100, wide_string_to_int("+-100"));
        assert_eq!(100, wide_string_to_int("++100"));
    }

    #[test]
    fn fxstring_byte_string_to_float() {
        assert_float_eq(0.0, string_to_float(b""));
        assert_float_eq(0.0, string_to_float(b"0"));
        assert_float_eq(0.0, string_to_float(b"0.0"));
        assert_float_eq(0.0, string_to_float(b"-0.0"));

        assert_float_eq(0.25, string_to_float(b"0.25"));
        assert_float_eq(0.25, string_to_float(b"+0.25"));
        assert_float_eq(-0.25, string_to_float(b"-0.25"));

        assert_float_eq(100.0, string_to_float(b"100"));
        assert_float_eq(100.0, string_to_float(b"100.0"));
        assert_float_eq(100.0, string_to_float(b"    100.0"));
        assert_float_eq(-100.0, string_to_float(b"-100.0000"));

        assert_float_eq(-100.0, string_to_float(b"--100.0"));
        assert_float_eq(-100.0, string_to_float(b"+-100.0"));
        assert_float_eq(100.0, string_to_float(b"++100.0"));

        assert_float_eq(
            3.402823e+38,
            string_to_float(b"340282300000000000000000000000000000000"),
        );
        assert_float_eq(
            -3.402823e+38,
            string_to_float(b"-340282300000000000000000000000000000000"),
        );

        assert_float_eq(1.000000119, string_to_float(b"1.000000119"));
        assert_float_eq(1.999999881, string_to_float(b"1.999999881"));

        assert_float_eq(0.25, wide_string_to_float("+0.25"));

        assert_float_eq(1.2e34, string_to_float(b"1.2e34"));

        assert_eq!(
            f32::INFINITY,
            string_to_float(b"999999999999999999999999999999999999999")
        );
        assert_eq!(
            f32::NEG_INFINITY,
            string_to_float(b"-999999999999999999999999999999999999999")
        );

        assert_float_eq(0.0, string_to_float(b"invalid"));

        // Test the exact float value. Use assert_eq, which does an exact
        // comparison, instead of assert_float_eq, which allows slight
        // precision error.
        assert_eq!(38.89528656005859375_f32, string_to_float(b"38.895285"));
    }

    #[test]
    fn fxstring_wide_string_to_float() {
        assert_float_eq(0.0, wide_string_to_float(""));
        assert_float_eq(0.0, wide_string_to_float("0"));
        assert_float_eq(0.0, wide_string_to_float("0.0"));
        assert_float_eq(0.0, wide_string_to_float("-0.0"));

        assert_float_eq(0.25, wide_string_to_float("0.25"));
        assert_float_eq(0.25, wide_string_to_float("+0.25"));
        assert_float_eq(-0.25, wide_string_to_float("-0.25"));

        assert_float_eq(100.0, wide_string_to_float("100"));
        assert_float_eq(100.0, wide_string_to_float("100.0"));
        assert_float_eq(100.0, wide_string_to_float("    100.0"));
        assert_float_eq(-100.0, wide_string_to_float("-100.0000"));

        assert_float_eq(-100.0, wide_string_to_float("--100.0"));
        assert_float_eq(-100.0, wide_string_to_float("+-100.0"));
        assert_float_eq(100.0, wide_string_to_float("++100.0"));

        assert_float_eq(
            3.402823e+38,
            wide_string_to_float("340282300000000000000000000000000000000"),
        );
        assert_float_eq(
            -3.402823e+38,
            wide_string_to_float("-340282300000000000000000000000000000000"),
        );

        assert_float_eq(1.000000119, wide_string_to_float("1.000000119"));
        assert_float_eq(1.999999881, wide_string_to_float("1.999999881"));

        assert_float_eq(0.25, wide_string_to_float("+0.25"));

        assert_float_eq(1.2e34, wide_string_to_float("1.2e34"));

        assert_eq!(
            f32::INFINITY,
            wide_string_to_float("999999999999999999999999999999999999999")
        );
        assert_eq!(
            f32::NEG_INFINITY,
            wide_string_to_float("-999999999999999999999999999999999999999")
        );

        assert_float_eq(0.0, wide_string_to_float("invalid"));
        assert_float_eq(123.0, wide_string_to_float("123\u{3132}\u{6162}.5"));
        assert_float_eq(0.0, wide_string_to_float("🎨987"));

        // Test the exact float value. Use assert_eq, which does an exact
        // comparison, instead of assert_float_eq, which allows slight
        // precision error.
        assert_eq!(38.89528656005859375_f32, wide_string_to_float("38.895285"));
    }

    #[test]
    fn fxstring_byte_string_to_double() {
        assert_double_eq(0.0, string_to_double(b""));
        assert_double_eq(0.0, string_to_double(b"0"));
        assert_double_eq(0.0, string_to_double(b"0.0"));
        assert_double_eq(0.0, string_to_double(b"-0.0"));

        assert_double_eq(0.25, string_to_double(b"0.25"));
        assert_double_eq(-0.25, string_to_double(b"-0.25"));

        assert_double_eq(100.0, string_to_double(b"100"));
        assert_double_eq(100.0, string_to_double(b"100.0"));
        assert_double_eq(100.0, string_to_double(b"    100.0"));
        assert_double_eq(-100.0, string_to_double(b"-100.0000"));

        assert_double_eq(
            3.402823e+38,
            string_to_double(b"340282300000000000000000000000000000000"),
        );
        assert_double_eq(
            -3.402823e+38,
            string_to_double(b"-340282300000000000000000000000000000000"),
        );

        assert_double_eq(1.000000119, string_to_double(b"1.000000119"));
        assert_double_eq(1.999999881, string_to_double(b"1.999999881"));

        assert_double_eq(0.25, string_to_double(b"+0.25"));

        assert_double_eq(1.2e34, string_to_double(b"1.2e34"));

        // 310 digits.
        let nines = "9".repeat(310);
        assert_eq!(f64::INFINITY, string_to_double(nines.as_bytes()));
        assert_eq!(
            f64::NEG_INFINITY,
            string_to_double(format!("-{nines}").as_bytes())
        );

        assert_double_eq(0.0, string_to_double(b"invalid"));

        // Test the exact double value. Use assert_eq, which does an exact
        // comparison, instead of assert_double_eq, which allows slight
        // precision error.
        assert_eq!(1.9998779296892903, string_to_double(b"1.99987792968929034"));
    }

    #[test]
    fn fxstring_wide_string_to_double() {
        assert_double_eq(0.0, wide_string_to_double(""));
        assert_double_eq(0.0, wide_string_to_double("0"));
        assert_double_eq(0.0, wide_string_to_double("0.0"));
        assert_double_eq(0.0, wide_string_to_double("-0.0"));

        assert_double_eq(0.25, wide_string_to_double("0.25"));
        assert_double_eq(-0.25, wide_string_to_double("-0.25"));

        assert_double_eq(100.0, wide_string_to_double("100"));
        assert_double_eq(100.0, wide_string_to_double("100.0"));
        assert_double_eq(100.0, wide_string_to_double("    100.0"));
        assert_double_eq(-100.0, wide_string_to_double("-100.0000"));

        assert_double_eq(
            3.402823e+38,
            wide_string_to_double("340282300000000000000000000000000000000"),
        );
        assert_double_eq(
            -3.402823e+38,
            wide_string_to_double("-340282300000000000000000000000000000000"),
        );

        assert_double_eq(1.000000119, wide_string_to_double("1.000000119"));
        assert_double_eq(1.999999881, wide_string_to_double("1.999999881"));

        assert_double_eq(0.25, wide_string_to_double("+0.25"));

        assert_double_eq(1.2e34, wide_string_to_double("1.2e34"));

        // 310 digits.
        let nines = "9".repeat(310);
        assert_eq!(f64::INFINITY, wide_string_to_double(&nines));
        assert_eq!(
            f64::NEG_INFINITY,
            wide_string_to_double(&format!("-{nines}"))
        );

        assert_double_eq(0.0, wide_string_to_double("invalid"));
        assert_float_eq(123.0, wide_string_to_double("123\u{3132}\u{6162}.5") as f32);
        assert_float_eq(0.0, wide_string_to_double("🎨987") as f32);

        // Test the exact double value. Use assert_eq, which does an exact
        // comparison, instead of assert_double_eq, which allows slight
        // precision error.
        assert_eq!(
            1.9998779296892903,
            wide_string_to_double("1.99987792968929034")
        );
    }

    // Not in PDFium: what fast_float reads besides numbers, and where a
    // number ends.
    #[test]
    fn string_to_float_edges() {
        assert_eq!(f32::INFINITY, string_to_float(b"inf"));
        assert_eq!(f32::NEG_INFINITY, string_to_float(b"-Infinity"));
        assert!(string_to_float(b"nan").is_nan());
        assert_eq!(0.0, string_to_float(b"."));
        assert_eq!(0.0, string_to_float(b"-"));
        assert_eq!(0.0, string_to_float(b"e5"));
        assert_eq!(0.5, string_to_float(b".5"));
        assert_eq!(-0.5, string_to_float(b"-.5"));
        assert_eq!(5.0, string_to_float(b"5."));
        assert_eq!(1.5, string_to_float(b"1.5.3"));
        assert_eq!(12.0, string_to_float(b"12abc"));
        assert_eq!(1.0, string_to_float(b"1e"));
        assert_eq!(0.0, string_to_float(b"1e-999"));
        assert!(string_to_float(b"-0").is_sign_negative());
        assert_eq!(0.0, string_to_double(b"1e-999"));
    }

    fn check_split(split: impl Fn(&str) -> Vec<String>) {
        assert_eq!(vec![""], split(""));
        assert_eq!(vec!["a"], split("a"));
        assert_eq!(vec!["", ""], split(","));
        assert_eq!(vec!["a", ""], split("a,"));
        assert_eq!(vec!["", "b"], split(",b"));
        assert_eq!(vec!["a", "b"], split("a,b"));
        assert_eq!(vec!["a", "b", ""], split("a,b,"));
        assert_eq!(vec!["a", "", ""], split("a,,"));
        assert_eq!(vec!["", "", "a"], split(",,a"));
    }

    // Covers `SplitByteString` and `SplitByteStringView`: one function
    // serves both.
    #[test]
    fn fxstring_split_byte_string() {
        check_split(|s| {
            split(s.as_bytes(), b',')
                .into_iter()
                .map(|part| String::from_utf8_lossy(part).into_owned())
                .collect()
        });
    }

    // Covers `SplitWideString` and `SplitWideStringView`.
    #[test]
    fn fxstring_split_wide_string() {
        check_split(|s| wide_split(s, ',').into_iter().map(str::to_owned).collect());
    }

    // Covers `ByteStringSplitEfficiency` and `ByteStringViewSplitEfficiency`.
    #[test]
    fn fxstring_byte_string_split_efficiency() {
        let commas = vec![b','; 50000];
        let result = split(&commas, b',');
        assert_eq!(commas.len() + 1, result.len());
        assert_eq!(Some(&b"".as_slice()), result.first());
        assert_eq!(Some(&b"".as_slice()), result.last());
    }

    // Covers `WideStringSplitEfficiency` and `WideStringViewSplitEfficiency`.
    #[test]
    fn fxstring_wide_string_split_efficiency() {
        let commas = ",".repeat(50000);
        let result = wide_split(&commas, ',');
        assert_eq!(commas.len() + 1, result.len());
        assert_eq!(Some(&""), result.first());
        assert_eq!(Some(&""), result.last());
    }
}
