// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxcrt/fx_safe_types.h, fx_types.h, and what PDFium
// uses of core/fxcrt/numerics/safe_math.h (`pdfium::CheckedNumeric`)

//! Checked arithmetic: `FX_SAFE_UINT32` and its relatives.
//!
//! A [`CheckedNumeric`] holds a value or, once an operation on it has left
//! the range of its type, nothing. Operands may be of any integer type, as in
//! C++: the result is computed exactly and then checked against the type of
//! the left-hand side.
//!
//! In C++ the type of a mixed expression is the larger of the two operand
//! types, so an intermediate result may leave the range of the left-hand
//! side as long as the value that is finally assigned fits. Here every
//! operation is checked against the left-hand side's type at once. Where the
//! C++ depends on the difference, start from the larger type.

use std::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign};

/// `FX_FILESIZE`: a file size or offset. Signed, so that -1 can mean an
/// error.
pub type FileSize = i64;

/// `pdfium::CheckedNumeric<T>`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckedNumeric<T>(Option<T>);

/// `FX_SAFE_UINT32`
pub type FxSafeUint32 = CheckedNumeric<u32>;
/// `FX_SAFE_INT32`
pub type FxSafeInt32 = CheckedNumeric<i32>;
/// `FX_SAFE_SIZE_T`
pub type FxSafeSizeT = CheckedNumeric<usize>;
/// `FX_SAFE_FILESIZE`
pub type FxSafeFileSize = CheckedNumeric<FileSize>;

/// An operand of checked arithmetic: any integer, or another checked value.
pub trait CheckedOperand: Copy {
    /// The value, or `None` if it is an invalid `CheckedNumeric`.
    fn to_i128(self) -> Option<i128>;
}

macro_rules! impl_checked_operand {
    ($($t:ty),*) => {$(
        impl CheckedOperand for $t {
            #[inline]
            fn to_i128(self) -> Option<i128> {
                Some(self as i128)
            }
        }

        impl CheckedOperand for CheckedNumeric<$t> {
            #[inline]
            fn to_i128(self) -> Option<i128> {
                self.0.map(|v| v as i128)
            }
        }

        impl From<$t> for CheckedNumeric<$t> {
            #[inline]
            fn from(value: $t) -> Self {
                CheckedNumeric(Some(value))
            }
        }
    )*};
}

impl_checked_operand!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl<T: Copy + TryFrom<i128>> CheckedNumeric<T> {
    /// `CheckedNumeric(T value)`
    #[inline]
    pub const fn new(value: T) -> Self {
        CheckedNumeric(Some(value))
    }

    /// A checked value from an integer of any type: invalid if it does not
    /// fit, as when a `CheckedNumeric` is assigned from another type.
    #[inline]
    pub fn from_value(value: impl CheckedOperand) -> Self {
        CheckedNumeric(value.to_i128().and_then(|v| T::try_from(v).ok()))
    }

    /// `IsValid`
    #[inline]
    pub fn is_valid(&self) -> bool {
        self.0.is_some()
    }

    /// `ValueOrDie`, without the dying: the value, or `None` when an
    /// operation overflowed.
    #[inline]
    pub fn value(&self) -> Option<T> {
        self.0
    }

    /// `ValueOrDefault`
    #[inline]
    pub fn value_or_default(&self, default: T) -> T {
        self.0.unwrap_or(default)
    }

    /// `Cast<Dst>`: the value in another type, invalid if it does not fit.
    #[inline]
    pub fn cast<U: Copy + TryFrom<i128>>(&self) -> CheckedNumeric<U>
    where
        Self: CheckedOperand,
    {
        CheckedNumeric::<U>::from_value(*self)
    }

    fn apply(self, rhs: impl CheckedOperand, op: impl FnOnce(i128, i128) -> Option<i128>) -> Self
    where
        Self: CheckedOperand,
    {
        let result = match (self.to_i128(), rhs.to_i128()) {
            (Some(lhs), Some(rhs)) => op(lhs, rhs),
            _ => None,
        };
        CheckedNumeric(result.and_then(|v| T::try_from(v).ok()))
    }
}

macro_rules! impl_op {
    ($trait:ident, $method:ident, $assign_trait:ident, $assign_method:ident, $op:expr) => {
        impl<T, R> $trait<R> for CheckedNumeric<T>
        where
            T: Copy + TryFrom<i128>,
            R: CheckedOperand,
            CheckedNumeric<T>: CheckedOperand,
        {
            type Output = CheckedNumeric<T>;

            #[inline]
            fn $method(self, rhs: R) -> CheckedNumeric<T> {
                self.apply(rhs, $op)
            }
        }

        impl<T, R> $assign_trait<R> for CheckedNumeric<T>
        where
            T: Copy + TryFrom<i128>,
            R: CheckedOperand,
            CheckedNumeric<T>: CheckedOperand,
        {
            #[inline]
            fn $assign_method(&mut self, rhs: R) {
                *self = self.apply(rhs, $op);
            }
        }
    };
}

impl_op!(Add, add, AddAssign, add_assign, i128::checked_add);
impl_op!(Sub, sub, SubAssign, sub_assign, i128::checked_sub);
impl_op!(Mul, mul, MulAssign, mul_assign, i128::checked_mul);
// Division by zero is invalid, as in C++.
impl_op!(Div, div, DivAssign, div_assign, i128::checked_div);

impl<T> Neg for CheckedNumeric<T>
where
    T: Copy + TryFrom<i128>,
    CheckedNumeric<T>: CheckedOperand,
{
    type Output = CheckedNumeric<T>;

    #[inline]
    fn neg(self) -> CheckedNumeric<T> {
        CheckedNumeric(
            self.to_i128()
                .and_then(i128::checked_neg)
                .and_then(|v| T::try_from(v).ok()),
        )
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/fx_safe_types_unittest.cpp. Its static
    // assertions are about `truncated_cast` and `sign_cast`, which are `as`
    // in Rust.

    use super::*;

    // PDFium relies on safe types handling the --2147483648 boundary
    // condition without overflow.
    #[test]
    fn fx_safe_types_unary_minus() {
        let safe_val = FxSafeInt32::new(i32::MIN);
        assert!(safe_val.is_valid());
        assert!(!(-safe_val).is_valid());
    }

    #[test]
    fn fx_safe_types_subtract_from_zero() {
        let safe_val = FxSafeInt32::new(i32::MIN);
        assert!(safe_val.is_valid());
        assert!(!(FxSafeInt32::new(0) - safe_val).is_valid());
    }

    // Not in PDFium.
    #[test]
    fn checked_arithmetic() {
        let mut v = FxSafeUint32::new(u32::MAX - 1);
        v += 1;
        assert_eq!(Some(u32::MAX), v.value());
        v += 1;
        assert!(!v.is_valid());
        // Once invalid, always invalid.
        v -= 10;
        assert!(!v.is_valid());
        assert_eq!(7, v.value_or_default(7));

        // Operands of other types, and of the other sign.
        assert_eq!(Some(5), (FxSafeUint32::new(10) + -5).value());
        assert_eq!(None, (FxSafeUint32::new(10) - 11).value());
        assert_eq!(None, (FxSafeUint32::new(10) + u64::MAX).value());
        assert_eq!(Some(40), (FxSafeSizeT::new(10) * 4u8).value());
        assert_eq!(None, (FxSafeSizeT::new(usize::MAX) * 2).value());
        assert_eq!(None, (FxSafeFileSize::new(i64::MAX) + 1usize).value());
        assert_eq!(Some(-1), (FxSafeFileSize::new(0) - 1u32).value());
        assert_eq!(
            None,
            (CheckedNumeric::<u64>::new(u64::MAX) * u64::MAX).value()
        );

        // The digits of a number, as `FX_Number` reads them.
        let mut digits = FxSafeUint32::new(0);
        for c in b"4294967295" {
            digits = digits * 10 + (c - b'0');
        }
        assert_eq!(Some(u32::MAX), digits.value());
        digits = digits * 10 + 6u8;
        assert!(!digits.is_valid());

        // Division.
        assert_eq!(Some(3), (FxSafeInt32::new(10) / 3).value());
        assert_eq!(Some(-3), (FxSafeInt32::new(-10) / 3).value());
        assert_eq!(None, (FxSafeInt32::new(10) / 0).value());
        assert_eq!(None, (FxSafeInt32::new(i32::MIN) / -1).value());

        // An invalid operand makes the result invalid.
        let invalid = FxSafeInt32::new(i32::MAX) + 1;
        assert!(!(FxSafeSizeT::new(1) + invalid).is_valid());
        assert_eq!(Some(3), (FxSafeSizeT::new(1) + FxSafeInt32::new(2)).value());

        // Conversions.
        assert_eq!(Some(7), FxSafeInt32::from(7).value());
        assert_eq!(Some(7usize), FxSafeFileSize::new(7).cast::<usize>().value());
        assert_eq!(None, FxSafeFileSize::new(-7).cast::<usize>().value());
        assert_eq!(None, FxSafeUint32::from_value(-1).value());
        assert_eq!(Some(1u32), FxSafeUint32::from_value(1i64).value());
        assert_eq!(Some(-7), (-FxSafeInt32::new(7)).value());
        assert_eq!(None, (-FxSafeUint32::new(7)).value());
    }
}
