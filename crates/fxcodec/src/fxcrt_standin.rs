// Copyright 2022 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/calculate_pitch.cpp, calculate_pitch.h,
// core/fxcrt/fx_extension.h (FX_INVALID_OFFSET)

//! Private stand-ins for the few things this crate needs that are not in
//! `fxcrt`: the pitch calculation of `fxge` (which depends on this crate, so
//! it cannot be taken from there) and `fxcrt::CeilDiv`. They are not
//! exported.

/// `FX_INVALID_OFFSET`: the "no offset" value of `bytes_consumed`. This one
/// is `fxcrt`'s own.
pub(crate) use fxcrt::extension::FX_INVALID_OFFSET;

/// `fxge::CalculatePitch8`: bytes in a row of `width_in_pixels` pixels, rows
/// starting on byte boundaries. `None` where `FX_SAFE_UINT32` is invalid.
pub(crate) fn calculate_pitch8(
    bits_per_component: u32,
    components: u32,
    width_in_pixels: i32,
) -> Option<u32> {
    let width = u32::try_from(width_in_pixels).ok()?;
    let pitch = bits_per_component
        .checked_mul(components)?
        .checked_mul(width)?;
    // `fxcrt::CeilDiv` rounds up without adding, so it cannot overflow.
    Some(pitch.div_ceil(8))
}

/// `fxge::CalculatePitch32`: bytes in a row of `width_in_pixels` pixels, rows
/// starting on 32-bit word boundaries.
pub(crate) fn calculate_pitch32(bits_per_pixel: i32, width_in_pixels: i32) -> Option<u32> {
    let bpp = u32::try_from(bits_per_pixel).ok()?;
    let width = u32::try_from(width_in_pixels).ok()?;
    let pitch = bpp.checked_mul(width)?;
    // Quantized to 32-bit word count, and then back to bytes.
    pitch.div_ceil(32).checked_mul(4)
}

/// `fxcrt::CeilDiv` for `int`.
pub(crate) fn ceil_div_i32(a: i32, b: i32) -> i32 {
    // The C++ computes `(a + b - 1) / b` in `int`; the callers here pass small
    // positive divisors.
    a.wrapping_add(b).wrapping_sub(1).wrapping_div(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pitch8() {
        assert_eq!(calculate_pitch8(8, 3, 2), Some(6));
        assert_eq!(calculate_pitch8(1, 1, 9), Some(2));
        assert_eq!(calculate_pitch8(0, 0, 0), Some(0));
        assert_eq!(calculate_pitch8(8, 3, -1), None);
        assert_eq!(calculate_pitch8(u32::MAX, 2, 1), None);
        assert_eq!(calculate_pitch8(16, 4, i32::MAX), None);
        assert_eq!(calculate_pitch8(1, 2, i32::MAX), Some(1 << 29));
    }

    #[test]
    fn pitch32() {
        assert_eq!(calculate_pitch32(1, 44), Some(8));
        assert_eq!(calculate_pitch32(1, 548), Some(72));
        assert_eq!(calculate_pitch32(24, 1), Some(4));
        assert_eq!(calculate_pitch32(-1, 1), None);
        assert_eq!(calculate_pitch32(1, -1), None);
        assert_eq!(calculate_pitch32(2, i32::MAX), Some(1 << 29));
    }
}
