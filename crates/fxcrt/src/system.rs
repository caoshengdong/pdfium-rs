// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/fx_system.cpp, fx_system.h

//! Replacements for C library functions whose behaviour PDFium pins down.
//!
//! Left out: `FXSYS_SetLastError`/`FXSYS_GetLastError`, `FXSYS_wcsftime` and
//! the in-place `FXSYS_strlwr`/`FXSYS_strupr`/`FXSYS_wcslwr`/`FXSYS_wcsupr`
//! (see `ByteString::make_lower` and `widestring::make_lower`).

use crate::extension::{fxsys_decimal_char_to_int, fxsys_is_decimal_digit, fxsys_towupper};

/// `FXSYS_PI`
pub const FXSYS_PI: f32 = std::f32::consts::PI;

/// `FXSYS_BEZIER`
#[allow(clippy::excessive_precision)]
pub const FXSYS_BEZIER: f32 = 0.5522847498308_f32;

/// `FXSYS_IsFloatZero`. The macro compares against the `double` constant
/// 0.0001, so the float is widened first.
#[inline]
pub fn fxsys_is_float_zero(f: f32) -> bool {
    let f = f as f64;
    f < 0.0001 && f > -0.0001
}

/// `FXSYS_IsFloatBigger`
#[inline]
pub fn fxsys_is_float_bigger(fa: f32, fb: f32) -> bool {
    fa > fb && !fxsys_is_float_zero(fa - fb)
}

/// `FXSYS_IsFloatSmaller`
#[inline]
pub fn fxsys_is_float_smaller(fa: f32, fb: f32) -> bool {
    fa < fb && !fxsys_is_float_zero(fa - fb)
}

/// `FXSYS_IsFloatEqual`
#[inline]
pub fn fxsys_is_float_equal(fa: f32, fb: f32) -> bool {
    fxsys_is_float_zero(fa - fb)
}

/// `FXSYS_roundf`: rounds half away from zero, clamps to the `int` range, and
/// maps NaN to 0.
pub fn fxsys_roundf(f: f32) -> i32 {
    if f.is_nan() {
        return 0;
    }
    if f < i32::MIN as f32 {
        return i32::MIN;
    }
    if f >= i32::MAX as f32 {
        return i32::MAX;
    }
    f.round() as i32
}

/// `FXSYS_round`: rounds half away from zero, clamps to the `int` range, and
/// maps NaN to 0.
pub fn fxsys_round(d: f64) -> i32 {
    if d.is_nan() {
        return 0;
    }
    if d < i32::MIN as f64 {
        return i32::MIN;
    }
    if d >= i32::MAX as f64 {
        return i32::MAX;
    }
    d.round() as i32
}

/// `FXSYS_sqrt2`: `sqrtf(a * a + b * b)`.
#[inline]
pub fn fxsys_sqrt2(a: f32, b: f32) -> f32 {
    (a * a + b * b).sqrt()
}

macro_rules! str_to_int {
    ($name:ident, $t:ty, $signed:expr) => {
        fn $name(str: &[u8]) -> $t {
            let mut it = str.iter().copied().peekable();
            // Process the sign.
            let neg = it.peek() == Some(&b'-');
            if neg || it.peek() == Some(&b'+') {
                it.next();
            }

            let mut num: $t = 0;
            for c in it {
                if !fxsys_is_decimal_digit(c) {
                    break;
                }
                let val = fxsys_decimal_char_to_int(c) as $t;
                if num > (<$t>::MAX - val) / 10 {
                    if neg && $signed {
                        // Return MIN when the represented number is signed
                        // type and is smaller than the min value.
                        return <$t>::MIN;
                    }
                    // Return MAX when the represented number is signed type
                    // and is larger than the max value, or the number is
                    // unsigned type and out of range.
                    return <$t>::MAX;
                }
                num = num * 10 + val;
            }
            // `~num + 1` in C++, which for unsigned types wraps.
            if neg { (!num).wrapping_add(1) } else { num }
        }
    };
}

str_to_int!(str_to_i32, i32, true);
str_to_int!(str_to_u32, u32, false);
str_to_int!(str_to_i64, i64, true);

/// `FXSYS_atoi`: parses an optional sign and decimal digits, stopping at the
/// first other byte; out of range values clamp to `i32::MIN`/`i32::MAX`.
pub fn fxsys_atoi(str: &[u8]) -> i32 {
    str_to_i32(str)
}

/// `FXSYS_atoui`: as [`fxsys_atoi`] for `uint32_t`. A minus sign negates
/// modulo 2^32 and out of range values give `u32::MAX`.
pub fn fxsys_atoui(str: &[u8]) -> u32 {
    str_to_u32(str)
}

/// `FXSYS_atoi64`: as [`fxsys_atoi`] for `int64_t`.
pub fn fxsys_atoi64(str: &[u8]) -> i64 {
    str_to_i64(str)
}

fn int_to_str(value: i64, radix: i32) -> String {
    if !(2..=16).contains(&radix) {
        return String::new();
    }
    if value == 0 {
        return "0".to_string();
    }
    let radix = radix as u64;
    let mut uvalue = value.unsigned_abs();
    let mut digits = Vec::new();
    while uvalue > 0 {
        digits.push(b"0123456789abcdef"[(uvalue % radix) as usize]);
        uvalue /= radix;
    }
    let mut out = String::with_capacity(digits.len() + 1);
    if value < 0 {
        out.push('-');
    }
    out.extend(digits.iter().rev().map(|&b| b as char));
    out
}

/// `FXSYS_itoa`: the number in a radix from 2 to 16, lower case, with a minus
/// sign for negative values (not two's complement). Any other radix gives an
/// empty string.
pub fn fxsys_itoa(value: i32, radix: i32) -> String {
    int_to_str(value as i64, radix)
}

/// `FXSYS_i64toa`: see [`fxsys_itoa`].
pub fn fxsys_i64toa(value: i64, radix: i32) -> String {
    int_to_str(value, radix)
}

/// `FXSYS_stricmp`: compares two byte strings ignoring ASCII case and returns
/// the difference of the first pair of bytes that differ (0 when equal). A NUL
/// byte ends a string, as it does in C.
///
/// Bytes are compared as unsigned values. In C++ the sign of the result for
/// bytes above 0x7F depends on whether `char` is signed on the platform.
pub fn fxsys_stricmp(str1: &[u8], str2: &[u8]) -> i32 {
    let mut i = 0;
    loop {
        let f = str1.get(i).copied().unwrap_or(0).to_ascii_uppercase() as i32;
        let l = str2.get(i).copied().unwrap_or(0).to_ascii_uppercase() as i32;
        i += 1;
        if f == 0 || f != l {
            return f - l;
        }
    }
}

/// `FXSYS_wcsicmp`: compares two strings by the simple upper-case mapping of
/// their characters and returns the difference of the first pair that differs.
pub fn fxsys_wcsicmp(str1: &str, str2: &str) -> i32 {
    let mut a = str1.chars();
    let mut b = str2.chars();
    loop {
        let f = a.next().map_or(0, |c| fxsys_towupper(c) as i32);
        let l = b.next().map_or(0, |c| fxsys_towupper(c) as i32);
        if f == 0 || f != l {
            return f - l;
        }
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/fx_system_unittest.cpp

    // 3.14159 is the value PDFium's tests round, not an attempt at pi.
    #![allow(clippy::approx_constant)]

    use super::*;

    #[test]
    fn fxsys_roundf_test() {
        assert_eq!(0, fxsys_roundf(0.0));
        assert_eq!(0, fxsys_roundf(-0.0));
        assert_eq!(0, fxsys_roundf(0.00001));
        assert_eq!(0, fxsys_roundf(-0.00001));
        assert_eq!(3, fxsys_roundf(3.14159));
        assert_eq!(4, fxsys_roundf(3.5));

        // Check for smallest non-zero float values.
        assert_eq!(0, fxsys_roundf(f32::MIN_POSITIVE));
        assert_eq!(0, fxsys_roundf(-f32::MIN_POSITIVE));

        // Halfway cases are rounded away from zero.
        assert_eq!(-3, fxsys_roundf(-3.14159));
        assert_eq!(-4, fxsys_roundf(-3.5));

        // Positive rounding stops at maximum int.
        assert_eq!(2147483520, fxsys_roundf(2.14748352e+9));

        // Using a slightly larger value, expect to see it be capped at MAX_INT.
        assert_eq!(2147483647, fxsys_roundf(2.14748365e+9));

        assert_eq!(2147483647, fxsys_roundf(2.14748365e+10));
        assert_eq!(2147483647, fxsys_roundf(f32::MAX));

        // Negative rounding stops at minimum int.
        assert_eq!(-2147483648, fxsys_roundf(-2.147483648e+10));
        assert_eq!(-2147483648, fxsys_roundf(-2.147483648e+9));
        assert_eq!(-2147483520, fxsys_roundf(-2.14748352e+9));
        assert_eq!(-2147483648, fxsys_roundf(-f32::MAX));

        // NaN should give zero.
        assert_eq!(0, fxsys_roundf(f32::NAN));
    }

    #[test]
    fn fxsys_round_test() {
        assert_eq!(0, fxsys_round(0.0));
        assert_eq!(0, fxsys_round(-0.0));
        assert_eq!(0, fxsys_round(0.00001));
        assert_eq!(0, fxsys_round(-0.00001));
        assert_eq!(3, fxsys_round(3.14159));
        assert_eq!(4, fxsys_round(3.5));

        // Check for smallest non-zero double values.
        assert_eq!(0, fxsys_round(f64::MIN_POSITIVE));
        assert_eq!(0, fxsys_round(-f64::MIN_POSITIVE));

        // Halfway cases are rounded away from zero.
        assert_eq!(-3, fxsys_round(-3.14159));
        assert_eq!(-4, fxsys_round(-3.5));

        // Positive rounding stops at maximum int.
        assert_eq!(2147483647, fxsys_round(2.147483647e+9));

        // Using a slightly larger value, expect to see it be capped at MAX_INT.
        assert_eq!(2147483647, fxsys_round(2.14748365e+9));

        assert_eq!(2147483647, fxsys_round(2.14748365e+10));
        assert_eq!(2147483647, fxsys_round(f64::MAX));

        // Negative rounding stops at minimum int.
        assert_eq!(-2147483648, fxsys_round(-2.1474836479999998e+9));
        assert_eq!(-2147483648, fxsys_round(-2.147483648e+9));
        assert_eq!(-2147483648, fxsys_round(-2.147483648e+10));
        assert_eq!(-2147483648, fxsys_round(-f64::MAX));

        // NaN should give zero.
        assert_eq!(0, fxsys_round(f64::NAN));
    }

    #[test]
    fn fxsys_itoa_invalid_radix() {
        assert_eq!("", fxsys_itoa(42, 17)); // Ours stops at 16.
        assert_eq!("", fxsys_itoa(42, 1));
        assert_eq!("", fxsys_itoa(42, 0));
        assert_eq!("", fxsys_itoa(42, -1));
    }

    #[test]
    fn fxsys_itoa_test() {
        assert_eq!("-80000000", fxsys_itoa(i32::MIN, 16));
        assert_eq!("-2147483648", fxsys_itoa(i32::MIN, 10));
        assert_eq!("-10000000000000000000000000000000", fxsys_itoa(i32::MIN, 2));

        assert_eq!("-1", fxsys_itoa(-1, 16));
        assert_eq!("-1", fxsys_itoa(-1, 10));
        assert_eq!("-1", fxsys_itoa(-1, 2));

        assert_eq!("0", fxsys_itoa(0, 16));
        assert_eq!("0", fxsys_itoa(0, 10));
        assert_eq!("0", fxsys_itoa(0, 2));

        assert_eq!("2a", fxsys_itoa(42, 16));
        assert_eq!("42", fxsys_itoa(42, 10));
        assert_eq!("101010", fxsys_itoa(42, 2));

        assert_eq!("7fffffff", fxsys_itoa(i32::MAX, 16));
        assert_eq!("2147483647", fxsys_itoa(i32::MAX, 10));
        assert_eq!("1111111111111111111111111111111", fxsys_itoa(i32::MAX, 2));
    }

    #[test]
    fn fxsys_i64toa_invalid_radix() {
        assert_eq!("", fxsys_i64toa(42, 17)); // Ours stops at 16.
        assert_eq!("", fxsys_i64toa(42, 1));
        assert_eq!("", fxsys_i64toa(42, 0));
        assert_eq!("", fxsys_i64toa(42, -1));
    }

    #[test]
    fn fxsys_i64toa_test() {
        assert_eq!("-8000000000000000", fxsys_i64toa(i64::MIN, 16));
        assert_eq!("-9223372036854775808", fxsys_i64toa(i64::MIN, 10));
        assert_eq!(
            "-1000000000000000000000000000000000000000000000000000000000000000",
            fxsys_i64toa(i64::MIN, 2)
        );

        assert_eq!("-1", fxsys_i64toa(-1, 16));
        assert_eq!("-1", fxsys_i64toa(-1, 10));
        assert_eq!("-1", fxsys_i64toa(-1, 2));

        assert_eq!("0", fxsys_i64toa(0, 16));
        assert_eq!("0", fxsys_i64toa(0, 10));
        assert_eq!("0", fxsys_i64toa(0, 2));

        assert_eq!("2a", fxsys_i64toa(42, 16));
        assert_eq!("42", fxsys_i64toa(42, 10));
        assert_eq!("101010", fxsys_i64toa(42, 2));

        assert_eq!("7fffffffffffffff", fxsys_i64toa(i64::MAX, 16));
        assert_eq!("9223372036854775807", fxsys_i64toa(i64::MAX, 10));
        assert_eq!(
            "111111111111111111111111111111111111111111111111111111111111111",
            fxsys_i64toa(i64::MAX, 2)
        );
    }

    #[test]
    fn fxsys_atoi_test() {
        assert_eq!(0, fxsys_atoi(b""));
        assert_eq!(0, fxsys_atoi(b"0"));
        assert_eq!(-1, fxsys_atoi(b"-1"));
        assert_eq!(2345, fxsys_atoi(b"2345"));
        assert_eq!(-2147483647, fxsys_atoi(b"-2147483647"));
        // Handle the sign.
        assert_eq!(-2345, fxsys_atoi(b"-2345"));
        assert_eq!(2345, fxsys_atoi(b"+2345"));
        // The max value.
        assert_eq!(2147483647, fxsys_atoi(b"2147483647"));
        // The min value.
        assert_eq!(-2147483647 - 1, fxsys_atoi(b"-2147483648"));
        // With invalid char.
        assert_eq!(9, fxsys_atoi(b"9x9"));

        // Out of range values.
        assert_eq!(2147483647, fxsys_atoi(b"2147483623423412348"));
        assert_eq!(2147483647, fxsys_atoi(b"2147483648"));
        assert_eq!(-2147483647 - 1, fxsys_atoi(b"-2147483650"));
    }

    #[test]
    fn fxsys_atoi64_test() {
        assert_eq!(0, fxsys_atoi64(b""));
        assert_eq!(0, fxsys_atoi64(b"0"));
        assert_eq!(-1, fxsys_atoi64(b"-1"));
        assert_eq!(2345, fxsys_atoi64(b"2345"));
        assert_eq!(-9223372036854775807, fxsys_atoi64(b"-9223372036854775807"));
        // Handle the sign.
        assert_eq!(-2345, fxsys_atoi64(b"-2345"));
        assert_eq!(2345, fxsys_atoi64(b"+2345"));
        // The max value.
        assert_eq!(9223372036854775807, fxsys_atoi64(b"9223372036854775807"));
        // The min value.
        assert_eq!(i64::MIN, fxsys_atoi64(b"-9223372036854775808"));
        // With invalid char.
        assert_eq!(9, fxsys_atoi64(b"9x9"));

        // Out of range values.
        assert_eq!(i64::MAX, fxsys_atoi64(b"922337203685471234123475807"));
        assert_eq!(i64::MAX, fxsys_atoi64(b"9223372036854775808"));
        assert_eq!(i64::MIN, fxsys_atoi64(b"-9223372036854775810"));
    }

    #[test]
    fn fxsys_atoui_test() {
        assert_eq!(0, fxsys_atoui(b""));
        assert_eq!(0, fxsys_atoui(b"0"));
        assert_eq!(4294967295, fxsys_atoui(b"-1"));
        assert_eq!(2345, fxsys_atoui(b"2345"));
        // Handle the sign.
        assert_eq!(4294964951, fxsys_atoui(b"-2345"));
        assert_eq!(2345, fxsys_atoui(b"+2345"));
        // The max value.
        assert_eq!(4294967295, fxsys_atoui(b"4294967295"));
        assert_eq!(9, fxsys_atoui(b"9x9"));

        // Out of range values.
        assert_eq!(4294967295, fxsys_atoui(b"2147483623423412348"));
        assert_eq!(4294967295, fxsys_atoui(b"4294967296"));
        assert_eq!(4294967295, fxsys_atoui(b"-4294967345"));
    }

    // Not in PDFium's unit tests.
    #[test]
    fn fxsys_stricmp_test() {
        assert_eq!(0, fxsys_stricmp(b"Hello", b"hELLO"));
        assert!(fxsys_stricmp(b"abc", b"abd") < 0);
        assert!(fxsys_stricmp(b"abcd", b"abc") > 0);
        assert_eq!(0, fxsys_stricmp(b"ab\0x", b"AB\0y"));
        assert_eq!(0, fxsys_wcsicmp("Stra\u{df}e", "STRA\u{df}E"));
        assert!(fxsys_wcsicmp("a", "b") < 0);
        assert!(fxsys_is_float_zero(0.00009));
        // 0.0001f is below the double 0.0001 the macro compares with.
        assert!(fxsys_is_float_zero(0.0001));
        assert!(!fxsys_is_float_zero(0.00011));
        assert!(fxsys_is_float_equal(1.0, 1.00005));
        assert!(fxsys_is_float_bigger(1.1, 1.0));
        assert!(!fxsys_is_float_smaller(1.0, 1.00005));
    }
}
