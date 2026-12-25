// Copyright 2018 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/fx_number.cpp, fx_number.h

//! The number of a PDF file: an integer or a real.

use crate::extension::fxsys_is_decimal_digit;
use crate::string::string_to_float;

/// `std::variant<uint32_t, int32_t, float>`
#[derive(Debug, Clone, Copy, PartialEq)]
enum Value {
    Unsigned(u32),
    Signed(i32),
    Float(f32),
}

/// `FX_Number`: a number as it is written in a PDF file. It is an integer
/// without a sign, an integer with a sign, or a real.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Number {
    value: Value,
}

impl Default for Number {
    /// `FX_Number()`: the unsigned integer 0.
    fn default() -> Self {
        Number {
            value: Value::Unsigned(0),
        }
    }
}

impl Number {
    /// `FX_Number()`: the unsigned integer 0.
    pub fn new() -> Self {
        Self::default()
    }

    /// `FX_Number(int32_t value)`
    pub fn from_signed(value: i32) -> Self {
        Number {
            value: Value::Signed(value),
        }
    }

    /// `FX_Number(float value)`
    pub fn from_float(value: f32) -> Self {
        Number {
            value: Value::Float(value),
        }
    }

    /// `FX_Number(ByteStringView str)`: reads a number.
    ///
    /// A string with a dot anywhere in it is a real. Otherwise it is an
    /// integer: digits after an optional sign, up to the first other byte.
    /// Without a sign the value is unsigned, so that the 32 bits of the
    /// encryption permissions can be written as a positive number. An
    /// integer that does not fit (in `uint32_t` without a sign, in `int32_t`
    /// with one) becomes a real.
    pub fn from_string(strc: &[u8]) -> Self {
        if strc.is_empty() {
            return Self::default();
        }

        if strc.contains(&b'.') {
            return Self::from_float(string_to_float(strc));
        }

        // Note, numbers in PDF are typically of the form 123, -123, etc. But,
        // for things like the Permissions on the encryption hash the number
        // is actually an unsigned value. We use a uint32_t so we can deal
        // with the unsigned and then check for overflow if the user actually
        // signed the value. The Permissions flag is listed in ISO
        // 32000-1:2008 spec, table 22.
        //
        // `FX_SAFE_UINT32`: `None` once it has overflowed.
        let mut unsigned_val: Option<u32> = Some(0);
        let mut is_signed = false;
        let mut negative = false;
        let mut cc = 0;
        if strc[0] == b'+' {
            is_signed = true;
            cc += 1;
        } else if strc[0] == b'-' {
            is_signed = true;
            negative = true;
            cc += 1;
        }

        while cc < strc.len() && fxsys_is_decimal_digit(strc[cc]) {
            // Do not break early on overflow so `cc` covers all digits for
            // the float fallback below.
            let digit = (strc[cc] - b'0') as u32;
            unsigned_val = unsigned_val
                .and_then(|v| v.checked_mul(10))
                .and_then(|v| v.checked_add(digit));
            cc += 1;
        }

        let Some(u_value) = unsigned_val else {
            // Value exceeds 32-bit integer range: treat as a real number.
            // Parse only the sign and digits consumed above so both paths
            // read the same prefix.
            return Self::from_float(string_to_float(&strc[..cc]));
        };

        if !is_signed {
            return Number {
                value: Value::Unsigned(u_value),
            };
        }

        // We have a sign, so if the value is outside the signed 32-bit
        // integer limits, treat it as a real number.
        const LIMIT: u32 = i32::MAX as u32;

        if u_value > (if negative { LIMIT + 1 } else { LIMIT }) {
            return Self::from_float(if negative {
                -(u_value as f32)
            } else {
                u_value as f32
            });
        }

        // Switch back to the int space so we can flip to a negative if we
        // need. `value` is usually positive, except in the corner case of
        // "-2147483648", where `u_value` is 2147483648 and the cast gives
        // -2147483648, which is also its own negation.
        let value = u_value as i32;
        Self::from_signed(if negative {
            value.wrapping_neg()
        } else {
            value
        })
    }

    /// `IsInteger`
    pub fn is_integer(&self) -> bool {
        matches!(self.value, Value::Unsigned(_) | Value::Signed(_))
    }

    /// `IsSigned`: whether the number had a sign or is a real.
    pub fn is_signed(&self) -> bool {
        matches!(self.value, Value::Signed(_) | Value::Float(_))
    }

    /// `GetSigned`: the number as an `int32_t`. An unsigned integer above
    /// `i32::MAX` wraps to a negative value; a real is truncated toward
    /// zero and saturates, with NaN as 0.
    pub fn get_signed(&self) -> i32 {
        match self.value {
            Value::Unsigned(value) => value as i32,
            Value::Signed(value) => value,
            // `pdfium::saturated_cast<int32_t>`, which is Rust's `as`.
            Value::Float(value) => value as i32,
        }
    }

    /// `GetFloat`
    pub fn get_float(&self) -> f32 {
        match self.value {
            Value::Unsigned(value) => value as f32,
            Value::Signed(value) => value as f32,
            Value::Float(value) => value,
        }
    }
}

impl From<i32> for Number {
    fn from(value: i32) -> Self {
        Self::from_signed(value)
    }
}

impl From<f32> for Number {
    fn from(value: f32) -> Self {
        Self::from_float(value)
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/fx_number_unittest.cpp

    use super::*;
    use crate::test_support::assert_float_eq;

    #[test]
    fn fxnumber_default() {
        let number = Number::new();
        assert!(number.is_integer());
        assert!(!number.is_signed());
        assert_eq!(0, number.get_signed());
        assert_float_eq(0.0, number.get_float());
    }

    #[test]
    fn fxnumber_from_signed() {
        let number = Number::from_signed(-128);
        assert!(number.is_integer());
        assert!(number.is_signed());
        assert_eq!(-128, number.get_signed());
        assert_float_eq(-128.0, number.get_float());

        // Show that assignment works.
        let number2 = number;
        assert!(number2.is_integer());
        assert!(number2.is_signed());
        assert_eq!(-128, number2.get_signed());
        assert_float_eq(-128.0, number2.get_float());
    }

    #[test]
    fn fxnumber_from_float() {
        let number = Number::from_float(-100.001);
        assert!(!number.is_integer());
        assert!(number.is_signed());
        assert_eq!(-100, number.get_signed());
        assert_float_eq(-100.001, number.get_float());

        // Show that assignment works.
        let number2 = number;
        assert!(!number2.is_integer());
        assert!(number2.is_signed());
        assert_eq!(-100, number2.get_signed());
        assert_float_eq(-100.001, number2.get_float());

        // Show positive saturation.
        let number3 = Number::from_float(1e17);
        assert!(!number3.is_integer());
        assert!(number3.is_signed());
        assert_eq!(i32::MAX, number3.get_signed());

        // Show negative saturation.
        let number4 = Number::from_float(-1e17);
        assert!(!number4.is_integer());
        assert!(number4.is_signed());
        assert_eq!(i32::MIN, number4.get_signed());
    }

    #[test]
    fn fxnumber_from_string_unsigned() {
        let test_func = |test_cases: &[(&str, i32)]| {
            for &(input, expected_output) in test_cases {
                let number = Number::from_string(input.as_bytes());
                assert!(number.is_integer(), "{input}");
                assert!(!number.is_signed(), "{input}");
                assert_eq!(expected_output, number.get_signed(), "{input}");
            }
        };

        const NORMAL_CASES: &[(&str, i32)] = &[("", 0), ("0", 0), ("10", 10)];
        test_func(NORMAL_CASES);

        // Values exceeding uint32_t overflow to float.
        const OVERFLOW_CASES: &[(&str, f32)] = &[
            ("4294967296", 4294967296.0),
            ("4294967297", 4294967296.0),
            ("5000000000", 5000000000.0),
            ("5000000000e5", 5000000000.0),
            ("4223423494965252", 4223423494965252.0),
            ("9223372036854775807", 9223372036854775808.0),
        ];
        for &(input, expected_float) in OVERFLOW_CASES {
            let number = Number::from_string(input.as_bytes());
            assert!(!number.is_integer(), "{input}");
            assert!(number.is_signed(), "{input}");
            assert_eq!(i32::MAX, number.get_signed(), "{input}");
            assert_float_eq(expected_float, number.get_float());
        }
        {
            // Value exceeds float range and overflows to +infinity.
            let number = Number::from_string(b"999999999999999999999999999999999999999");
            assert!(!number.is_integer());
            assert!(number.is_signed());
            assert_eq!(i32::MAX, number.get_signed());
            assert_eq!(f32::INFINITY, number.get_float());
        }

        // No explicit sign will allow the number to go negative if retrieved
        // as a signed value. This is needed for things like the encryption
        // permissions flag (ISO 32000-1:2008 spec, table 22.)
        const NEGATIVE_CASES: &[(&str, i32)] = &[
            ("4294965252", -2044),
            ("4294967247", -49),
            ("4294967248", -48),
            ("4294967292", -4),
            ("4294967295", -1),
        ];
        test_func(NEGATIVE_CASES);
    }

    #[test]
    fn fxnumber_from_string_signed() {
        {
            let number = Number::from_string(b"-0");
            assert!(number.is_integer());
            assert!(number.is_signed());
            assert_eq!(0, number.get_signed());
        }
        {
            let number = Number::from_string(b"+0");
            assert!(number.is_integer());
            assert!(number.is_signed());
            assert_eq!(0, number.get_signed());
        }
        {
            let number = Number::from_string(b"-10");
            assert!(number.is_integer());
            assert!(number.is_signed());
            assert_eq!(-10, number.get_signed());
        }
        {
            let number = Number::from_string(b"+10");
            assert!(number.is_integer());
            assert!(number.is_signed());
            assert_eq!(10, number.get_signed());
        }
        {
            let number = Number::from_string(b"-2147483648");
            assert!(number.is_integer());
            assert!(number.is_signed());
            assert_eq!(i32::MIN, number.get_signed());
        }
        {
            let number = Number::from_string(b"+2147483647");
            assert!(number.is_integer());
            assert!(number.is_signed());
            assert_eq!(i32::MAX, number.get_signed());
        }
        // Values outside signed int32_t range become float.
        const OVERFLOW_CASES: &[(&str, i32, f32)] = &[
            ("-2147483649", i32::MIN, -2147483648.0),
            ("-2147483649e5", i32::MIN, -2147483648.0),
            ("+2147483648", i32::MAX, 2147483648.0),
            ("+2147483648e5", i32::MAX, 2147483648.0),
            ("-4294967295", i32::MIN, -4294967296.0),
            ("+4294967295", i32::MAX, 4294967296.0),
            ("-4294967296", i32::MIN, -4294967296.0),
            ("+4294967296", i32::MAX, 4294967296.0),
            ("-5000000000e5", i32::MIN, -5000000000.0),
            ("+5000000000e5", i32::MAX, 5000000000.0),
            ("-9223372036854775808", i32::MIN, -9223372036854775808.0),
            ("+9223372036854775807", i32::MAX, 9223372036854775808.0),
        ];
        for &(input, expected_signed, expected_float) in OVERFLOW_CASES {
            let number = Number::from_string(input.as_bytes());
            assert!(!number.is_integer(), "{input}");
            assert!(number.is_signed(), "{input}");
            assert_eq!(expected_signed, number.get_signed(), "{input}");
            assert_float_eq(expected_float, number.get_float());
        }
        {
            // Value exceeds negative float range and overflows to -infinity.
            let number = Number::from_string(b"-999999999999999999999999999999999999999");
            assert!(!number.is_integer());
            assert!(number.is_signed());
            assert_eq!(i32::MIN, number.get_signed());
            assert_eq!(f32::NEG_INFINITY, number.get_float());
        }
        {
            // Value exceeds positive float range and overflows to +infinity.
            let number = Number::from_string(b"+999999999999999999999999999999999999999");
            assert!(!number.is_integer());
            assert!(number.is_signed());
            assert_eq!(i32::MAX, number.get_signed());
            assert_eq!(f32::INFINITY, number.get_float());
        }
    }

    #[test]
    fn fxnumber_from_string_float() {
        let number = Number::from_string(b"3.24");
        assert_float_eq(3.24, number.get_float());
    }

    // Not in PDFium: what is not a number, and where an integer ends.
    #[test]
    fn fxnumber_from_string_edges() {
        let check_unsigned = |input: &str, expected: i32| {
            let number = Number::from_string(input.as_bytes());
            assert!(number.is_integer() && !number.is_signed(), "{input}");
            assert_eq!(expected, number.get_signed(), "{input}");
        };
        check_unsigned("abc", 0);
        check_unsigned("12abc", 12);
        check_unsigned("1e5", 1);
        check_unsigned("2147483648", i32::MIN);
        check_unsigned("0000000000000012", 12);

        let check_signed = |input: &str, expected: i32| {
            let number = Number::from_string(input.as_bytes());
            assert!(number.is_integer() && number.is_signed(), "{input}");
            assert_eq!(expected, number.get_signed(), "{input}");
        };
        check_signed("-", 0);
        check_signed("+", 0);
        check_signed("--5", 0);
        check_signed("-12abc", -12);
        check_signed("-2147483647", -2147483647);

        let check_float = |input: &str, expected: f32| {
            let number = Number::from_string(input.as_bytes());
            assert!(!number.is_integer() && number.is_signed(), "{input}");
            assert_eq!(expected, number.get_float(), "{input}");
        };
        check_float(".", 0.0);
        check_float("-.5", -0.5);
        check_float("5.", 5.0);
        check_float("--5.5", -5.5);
        check_float("abc.", 0.0);
        check_float("1.5e2", 150.0);
        // A dot anywhere makes the whole string a real.
        check_float("12abc.5", 12.0);

        assert_eq!(0, Number::from_float(f32::NAN).get_signed());
        assert_eq!(-2, Number::from_float(-2.9).get_signed());
        assert_eq!(Number::from(7), Number::from_signed(7));
        assert_eq!(Number::from(7.5), Number::from_float(7.5));
        assert_eq!(4294967296.0, Number::from_string(b"4294967295").get_float());
    }
}
