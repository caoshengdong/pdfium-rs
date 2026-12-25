// Copyright 2024 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Test helpers standing in for the googletest macros PDFium's unit tests use.

/// `EXPECT_FLOAT_EQ`: equal within 4 units in the last place; NaN is never
/// equal.
#[track_caller]
pub(crate) fn assert_float_eq(expected: f32, actual: f32) {
    fn biased(bits: u32) -> u32 {
        const SIGN: u32 = 0x8000_0000;
        if bits & SIGN != 0 {
            (!bits).wrapping_add(1)
        } else {
            SIGN | bits
        }
    }
    let ok = !expected.is_nan() && !actual.is_nan() && {
        let a = biased(expected.to_bits());
        let b = biased(actual.to_bits());
        a.abs_diff(b) <= 4
    };
    assert!(ok, "expected {expected:?}, got {actual:?}");
}

/// `EXPECT_DOUBLE_EQ`
#[track_caller]
pub(crate) fn assert_double_eq(expected: f64, actual: f64) {
    fn biased(bits: u64) -> u64 {
        const SIGN: u64 = 0x8000_0000_0000_0000;
        if bits & SIGN != 0 {
            (!bits).wrapping_add(1)
        } else {
            SIGN | bits
        }
    }
    let ok = !expected.is_nan() && !actual.is_nan() && {
        let a = biased(expected.to_bits());
        let b = biased(actual.to_bits());
        a.abs_diff(b) <= 4
    };
    assert!(ok, "expected {expected:?}, got {actual:?}");
}

/// `EXPECT_NEAR`
#[track_caller]
pub(crate) fn assert_near(expected: f64, actual: f64, abs_error: f64) {
    assert!(
        (expected - actual).abs() <= abs_error,
        "expected {expected:?} within {abs_error:?}, got {actual:?}"
    );
}
