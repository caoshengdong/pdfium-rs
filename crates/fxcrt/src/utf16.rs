// Copyright 2023 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxcrt/utf16.h

//! UTF-16 surrogate arithmetic.

/// `pdfium::kSurrogateBits`: the number of bits in a surrogate code unit that
/// carry data.
pub const SURROGATE_BITS: u32 = 10;

/// `pdfium::kSurrogateMask`
pub const SURROGATE_MASK: u16 = (1 << SURROGATE_BITS) - 1;

/// `pdfium::kMinimumSupplementaryCodePoint`
pub const MINIMUM_SUPPLEMENTARY_CODE_POINT: u32 = 0x10000;

/// `pdfium::kMaximumSupplementaryCodePoint`
pub const MAXIMUM_SUPPLEMENTARY_CODE_POINT: u32 = MINIMUM_SUPPLEMENTARY_CODE_POINT
    + (((SURROGATE_MASK as u32) << SURROGATE_BITS) | SURROGATE_MASK as u32);

/// `pdfium::kMinimumHighSurrogateCodeUnit`
pub const MINIMUM_HIGH_SURROGATE_CODE_UNIT: u16 = 0xd800;

/// `pdfium::kMaximumHighSurrogateCodeUnit`
pub const MAXIMUM_HIGH_SURROGATE_CODE_UNIT: u16 = MINIMUM_HIGH_SURROGATE_CODE_UNIT | SURROGATE_MASK;

/// `pdfium::kMinimumLowSurrogateCodeUnit`
pub const MINIMUM_LOW_SURROGATE_CODE_UNIT: u16 = MAXIMUM_HIGH_SURROGATE_CODE_UNIT + 1;

/// `pdfium::kMaximumLowSurrogateCodeUnit`
pub const MAXIMUM_LOW_SURROGATE_CODE_UNIT: u16 = MINIMUM_LOW_SURROGATE_CODE_UNIT | SURROGATE_MASK;

/// `pdfium::IsSupplementary`: whether the code point is above the Basic
/// Multilingual Plane.
#[inline]
pub const fn is_supplementary(code_point: u32) -> bool {
    code_point >= MINIMUM_SUPPLEMENTARY_CODE_POINT && code_point <= MAXIMUM_SUPPLEMENTARY_CODE_POINT
}

/// `pdfium::IsHighSurrogate`
#[inline]
pub const fn is_high_surrogate(code_point: u32) -> bool {
    code_point >= MINIMUM_HIGH_SURROGATE_CODE_UNIT as u32
        && code_point <= MAXIMUM_HIGH_SURROGATE_CODE_UNIT as u32
}

/// `pdfium::IsLowSurrogate`
#[inline]
pub const fn is_low_surrogate(code_point: u32) -> bool {
    code_point >= MINIMUM_LOW_SURROGATE_CODE_UNIT as u32
        && code_point <= MAXIMUM_LOW_SURROGATE_CODE_UNIT as u32
}

/// `pdfium::SurrogatePair`: a UTF-16 surrogate pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurrogatePair {
    high: u16,
    low: u16,
}

impl SurrogatePair {
    /// `SurrogatePair(char16_t high, char16_t low)`. The caller checks that
    /// `high` and `low` are a high and a low surrogate.
    #[inline]
    pub const fn new(high: u16, low: u16) -> Self {
        debug_assert!(is_high_surrogate(high as u32));
        debug_assert!(is_low_surrogate(low as u32));
        Self { high, low }
    }

    /// `SurrogatePair(char32_t code_point)`. The caller checks that
    /// `code_point` is supplementary; other values wrap, as in C++.
    #[inline]
    pub const fn from_code_point(code_point: u32) -> Self {
        debug_assert!(is_supplementary(code_point));
        let code_point = code_point.wrapping_sub(MINIMUM_SUPPLEMENTARY_CODE_POINT);
        let high = ((code_point >> SURROGATE_BITS) as u16) & SURROGATE_MASK;
        let low = (code_point as u16) & SURROGATE_MASK;
        Self {
            high: MINIMUM_HIGH_SURROGATE_CODE_UNIT | high,
            low: MINIMUM_LOW_SURROGATE_CODE_UNIT | low,
        }
    }

    /// `high`
    #[inline]
    pub const fn high(&self) -> u16 {
        self.high
    }

    /// `low`
    #[inline]
    pub const fn low(&self) -> u16 {
        self.low
    }

    /// `ToCodePoint`
    #[inline]
    pub const fn to_code_point(&self) -> u32 {
        let mut code_point = (self.low & SURROGATE_MASK) as u32;
        code_point |= ((self.high & SURROGATE_MASK) as u32) << SURROGATE_BITS;
        MINIMUM_SUPPLEMENTARY_CODE_POINT + code_point
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/utf16_unittest.cpp

    use super::*;

    const _: () = {
        assert!(SURROGATE_MASK == 0x3ff);
        assert!(MAXIMUM_SUPPLEMENTARY_CODE_POINT == 0x10ffff);
        assert!(MAXIMUM_HIGH_SURROGATE_CODE_UNIT == 0xdbff);
        assert!(MINIMUM_LOW_SURROGATE_CODE_UNIT == 0xdc00);
        assert!(MAXIMUM_LOW_SURROGATE_CODE_UNIT == 0xdfff);

        assert!(!is_supplementary(0xffff));
        assert!(is_supplementary(0x10000));
        assert!(is_supplementary(0x10ffff));
        assert!(!is_supplementary(0x110000));

        assert!(!is_high_surrogate(0xd7ff));
        assert!(is_high_surrogate(0xd800));
        assert!(is_high_surrogate(0xdbff));
        assert!(!is_high_surrogate(0xdc00));

        assert!(!is_low_surrogate(0xdbff));
        assert!(is_low_surrogate(0xdc00));
        assert!(is_low_surrogate(0xdfff));
        assert!(!is_low_surrogate(0xe000));

        assert!(SurrogatePair::new(0xd800, 0xdc00).high() == 0xd800);
        assert!(SurrogatePair::new(0xd800, 0xdc00).low() == 0xdc00);
        assert!(SurrogatePair::new(0xd800, 0xdc00).to_code_point() == 0x10000);
        assert!(SurrogatePair::new(0xdbff, 0xdfff).high() == 0xdbff);
        assert!(SurrogatePair::new(0xdbff, 0xdfff).low() == 0xdfff);
        assert!(SurrogatePair::new(0xdbff, 0xdfff).to_code_point() == 0x10ffff);

        assert!(SurrogatePair::from_code_point(0x10000).high() == 0xd800);
        assert!(SurrogatePair::from_code_point(0x10000).low() == 0xdc00);
        assert!(SurrogatePair::from_code_point(0x10000).to_code_point() == 0x10000);
        assert!(SurrogatePair::from_code_point(0x10ffff).high() == 0xdbff);
        assert!(SurrogatePair::from_code_point(0x10ffff).low() == 0xdfff);
        assert!(SurrogatePair::from_code_point(0x10ffff).to_code_point() == 0x10ffff);
    };

    #[test]
    fn surrogate_pair_test_round_trip() {
        for code_point in MINIMUM_SUPPLEMENTARY_CODE_POINT..=MAXIMUM_SUPPLEMENTARY_CODE_POINT {
            let from_code_point = SurrogatePair::from_code_point(code_point);
            assert_eq!(code_point, from_code_point.to_code_point());

            let from_pair = SurrogatePair::new(from_code_point.high(), from_code_point.low());
            assert_eq!(from_code_point.high(), from_pair.high());
            assert_eq!(from_code_point.low(), from_pair.low());
            assert_eq!(code_point, from_pair.to_code_point());
        }
    }
}
