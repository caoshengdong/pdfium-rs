// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/fx_ceil_log2.h, core/fxcrt/fx_ceil_div.h,
// core/fxcrt/fx_safe_types.h (the parts the JBIG2 decoder uses)

//! Everything this crate takes from outside `core/fxcodec/jbig2`, in one
//! place: `FX_RECT` from `fxcrt`, `FaxModule::FaxG4Decode` from `fxcodec`,
//! and a few helpers that are too small to be worth a dependency.

pub use fxcodec::fax::fax_g4_decode;
pub use fxcodec::fx_codec::FxCodecStatus;
pub use fxcrt::coordinates::Rect;

/// `fxcrt::CeilLog2`
pub(crate) fn ceil_log2(value: u32) -> u8 {
    let mut temp: u8 = 0;
    // Above `1 << 31` the C++ loop would shift by 32, which is undefined;
    // stop at 32. The decoder never asks for more than a few million.
    while temp < 32 && (1u32 << temp) < value {
        temp += 1;
    }
    temp
}

/// `fxcrt::CeilDiv` for `uint32_t`.
pub(crate) fn ceil_div_u32(dividend: u32, divisor: u32) -> u32 {
    dividend.div_ceil(divisor)
}

/// `FX_SAFE_INT32` (`pdfium::CheckedNumeric<int32_t>`): a value that stays
/// invalid once an operation on it has left the range of `int32_t`. The
/// operations compute the exact result first, as the C++ ones do when their
/// operands differ in type, and then check that it fits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SafeI32(Option<i32>);

impl SafeI32 {
    pub(crate) fn new(value: i32) -> Self {
        SafeI32(Some(value))
    }

    /// `ValueOrDie`, without the dying.
    pub(crate) fn value(self) -> Option<i32> {
        self.0
    }

    /// `operator+=` with any integer operand of up to 32 bits.
    pub(crate) fn add(self, rhs: i64) -> Self {
        SafeI32(self.0.and_then(|v| i32::try_from(i64::from(v) + rhs).ok()))
    }

    /// `operator+=` with another checked value.
    pub(crate) fn add_safe(self, rhs: SafeI32) -> Self {
        match rhs.0 {
            Some(r) => self.add(i64::from(r)),
            None => SafeI32(None),
        }
    }

    /// `operator*=` with any integer operand of up to 32 bits.
    pub(crate) fn mul(self, rhs: i64) -> Self {
        SafeI32(self.0.and_then(|v| {
            i64::from(v)
                .checked_mul(rhs)
                .and_then(|r| i32::try_from(r).ok())
        }))
    }

    /// Unary `operator-`.
    pub(crate) fn neg(self) -> Self {
        SafeI32(self.0.and_then(i32::checked_neg))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ceil_log2_values() {
        assert_eq!(ceil_log2(0), 0);
        assert_eq!(ceil_log2(1), 0);
        assert_eq!(ceil_log2(2), 1);
        assert_eq!(ceil_log2(3), 2);
        assert_eq!(ceil_log2(4), 2);
        assert_eq!(ceil_log2(5), 3);
        assert_eq!(ceil_log2(1 << 20), 20);
        assert_eq!(ceil_log2((1 << 20) + 1), 21);
        assert_eq!(ceil_log2(u32::MAX), 32);
    }

    #[test]
    fn safe_i32_stays_invalid() {
        let v = SafeI32::new(i32::MAX).add(1);
        assert_eq!(v.value(), None);
        assert_eq!(v.add(-10).value(), None);
        assert_eq!(SafeI32::new(5).add(i64::from(u32::MAX)).value(), None);
        assert_eq!(SafeI32::new(-5).mul(3).value(), Some(-15));
        assert_eq!(SafeI32::new(i32::MIN).neg().value(), None);
        assert_eq!(SafeI32::new(7).neg().value(), Some(-7));
    }
}
