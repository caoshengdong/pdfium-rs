// Copyright 2024 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The part of `fast_float::from_chars` (third_party/fast_float, v9.0.1) that
//! PDFium's number parsing depends on: which prefix of the input is taken as
//! a number. The conversion itself is done by Rust's `str::parse`, which like
//! fast_float rounds correctly, so both give the same value for the same
//! prefix.

use std::str::FromStr;

/// What `fast_float::from_chars` reports.
pub(crate) struct FromCharsResult<T> {
    /// The value, or `None` for `std::errc::invalid_argument`. Overflow gives
    /// an infinity and underflow a zero (`std::errc::result_out_of_range` in
    /// fast_float, which PDFium treats as success).
    pub value: Option<T>,
    /// The number of bytes consumed (`result.ptr - first`). On error this is
    /// 0.
    pub len: usize,
}

/// The float types `from_chars` is used with.
pub(crate) trait Float: FromStr + Copy {
    const NAN: Self;
    const INFINITY: Self;
    fn negate(self) -> Self;
}

impl Float for f32 {
    const NAN: f32 = f32::NAN;
    const INFINITY: f32 = f32::INFINITY;
    fn negate(self) -> f32 {
        -self
    }
}

impl Float for f64 {
    const NAN: f64 = f64::NAN;
    const INFINITY: f64 = f64::INFINITY;
    fn negate(self) -> f64 {
        -self
    }
}

/// `fast_float::from_chars` with `chars_format::general`, and with
/// `chars_format::allow_leading_plus` when `allow_leading_plus` is set.
pub(crate) fn from_chars<T: Float>(s: &[u8], allow_leading_plus: bool) -> FromCharsResult<T> {
    const INVALID: usize = usize::MAX;
    let invalid = || FromCharsResult {
        value: None,
        len: 0,
    };
    let Some(&first) = s.first() else {
        return invalid();
    };

    // parse_number_string()
    let mut p = 0;
    let negative = first == b'-';
    let mut valid = true;
    if negative || (allow_leading_plus && first == b'+') {
        p += 1;
        // A sign must be followed by an integer or the dot.
        match s.get(p) {
            Some(c) if c.is_ascii_digit() || *c == b'.' => {}
            _ => valid = false,
        }
    }
    let mut end = INVALID;
    let mut int_part: &[u8] = &[];
    let mut frac_part: &[u8] = &[];
    let mut exp_part: &[u8] = &[];
    if valid {
        let start_digits = p;
        while s.get(p).is_some_and(u8::is_ascii_digit) {
            p += 1;
        }
        int_part = &s[start_digits..p];
        if s.get(p) == Some(&b'.') {
            p += 1;
            let before = p;
            while s.get(p).is_some_and(u8::is_ascii_digit) {
                p += 1;
            }
            frac_part = &s[before..p];
        }
        if int_part.is_empty() && frac_part.is_empty() {
            // We must have encountered at least one integer.
            valid = false;
        } else {
            if matches!(s.get(p), Some(b'e' | b'E')) {
                let location_of_e = p;
                p += 1;
                let exp_start = p;
                if matches!(s.get(p), Some(b'-' | b'+')) {
                    p += 1;
                }
                if s.get(p).is_some_and(u8::is_ascii_digit) {
                    while s.get(p).is_some_and(u8::is_ascii_digit) {
                        p += 1;
                    }
                    exp_part = &s[exp_start..p];
                } else {
                    // Fixed notation is allowed too, so the 'e' is ignored.
                    p = location_of_e;
                }
            }
            end = p;
        }
    }

    if !valid {
        return parse_infnan(s, allow_leading_plus);
    }

    // The same number in a form `str::parse` is sure to accept.
    let mut text = String::with_capacity(int_part.len() + frac_part.len() + exp_part.len() + 6);
    if negative {
        text.push('-');
    }
    let push_digits = |text: &mut String, digits: &[u8]| {
        if digits.is_empty() {
            text.push('0');
        } else {
            text.extend(digits.iter().map(|&b| b as char));
        }
    };
    push_digits(&mut text, int_part);
    text.push('.');
    push_digits(&mut text, frac_part);
    if !exp_part.is_empty() {
        text.push('e');
        text.extend(exp_part.iter().map(|&b| b as char));
    }
    match text.parse::<T>() {
        Ok(value) => FromCharsResult {
            value: Some(value),
            len: end,
        },
        // Not reachable: `text` is always a valid float literal.
        Err(_) => invalid(),
    }
}

/// `fast_float::detail::parse_infnan`: what is tried when the input is not a
/// number: "nan", "nan(...)", "inf" and "infinity", in any case, after an
/// optional sign.
fn parse_infnan<T: Float>(s: &[u8], allow_leading_plus: bool) -> FromCharsResult<T> {
    let mut first = 0;
    let minus_sign = s.first() == Some(&b'-');
    if minus_sign || (allow_leading_plus && s.first() == Some(&b'+')) {
        first += 1;
    }
    let rest = &s[first..];
    let starts_with = |word: &[u8]| {
        rest.len() >= word.len() && rest[..word.len()].eq_ignore_ascii_case(word)
    };
    let signed = |v: T| if minus_sign { v.negate() } else { v };
    if starts_with(b"nan") {
        let mut len = first + 3;
        // Check for a possible nan(n-char-seq-opt).
        if s.get(len) == Some(&b'(') {
            for (i, &c) in s.iter().enumerate().skip(len + 1) {
                if c == b')' {
                    len = i + 1;
                    break;
                } else if !(c.is_ascii_alphanumeric() || c == b'_') {
                    break;
                }
            }
        }
        return FromCharsResult {
            value: Some(signed(T::NAN)),
            len,
        };
    }
    if starts_with(b"inf") {
        let len = if starts_with(b"infinity") {
            first + 8
        } else {
            first + 3
        };
        return FromCharsResult {
            value: Some(signed(T::INFINITY)),
            len,
        };
    }
    FromCharsResult {
        value: None,
        len: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> (Option<f64>, usize) {
        let r = from_chars::<f64>(s.as_bytes(), false);
        (r.value, r.len)
    }

    #[test]
    fn prefixes() {
        assert_eq!((Some(1.0), 1), parse("1"));
        assert_eq!((Some(1.0), 2), parse("1."));
        assert_eq!((Some(0.5), 2), parse(".5"));
        assert_eq!((Some(-0.5), 3), parse("-.5"));
        assert_eq!((None, 0), parse("."));
        assert_eq!((None, 0), parse("-"));
        assert_eq!((None, 0), parse("+1"));
        assert_eq!((None, 0), parse(""));
        assert_eq!((None, 0), parse("e5"));
        assert_eq!((Some(1.0), 1), parse("1e"));
        assert_eq!((Some(1.0), 1), parse("1e+"));
        assert_eq!((Some(1.0), 1), parse("1e-x"));
        assert_eq!((Some(100.0), 3), parse("1e2"));
        assert_eq!((Some(100.0), 4), parse("1E+2"));
        assert_eq!((Some(0.01), 5), parse("1.e-2x"));
        assert_eq!((Some(1.5), 3), parse("1.5.3"));
        assert_eq!((Some(12.0), 2), parse("12abc"));
        assert_eq!((Some(f64::INFINITY), 5), parse("1e999"));
        assert_eq!((Some(0.0), 6), parse("1e-999"));
        assert_eq!((Some(f64::INFINITY), 3), parse("inf"));
        assert_eq!((Some(f64::INFINITY), 3), parse("InFin"));
        assert_eq!((Some(f64::NEG_INFINITY), 9), parse("-INFINITY"));
        assert!(parse("nan").0.unwrap().is_nan());
        assert_eq!(3, parse("nan").1);
        assert_eq!(8, parse("NaN(ab_1)").1 - 1);
        assert_eq!(3, parse("nan(a-b)").1);
        assert_eq!(3, parse("nan(ab").1);
        assert_eq!((None, 0), parse("-x"));
        assert_eq!((None, 0), parse("na"));

        let r = from_chars::<f32>(b"+1.5", true);
        assert_eq!((Some(1.5), 4), (r.value, r.len));
        let r = from_chars::<f32>(b"+inf", true);
        assert_eq!((Some(f32::INFINITY), 4), (r.value, r.len));
        let r = from_chars::<f32>(b"-0", true);
        assert!(r.value.unwrap().is_sign_negative());
    }
}
