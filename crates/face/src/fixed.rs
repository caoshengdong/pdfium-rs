// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Not a port: the fixed-point arithmetic that FreeType's results are made of
// (16.16 products, quotients and vector lengths), written from its documented
// behaviour so that this crate gives PDFium the numbers FreeType would.

//! 16.16 fixed-point arithmetic with FreeType's rounding.

/// One in 16.16.
pub const ONE: i64 = 0x10000;

/// `FT_MulFix`: `a * b / 0x10000`, rounded to nearest, ties away from zero.
pub fn mul_fix(a: i64, b: i64) -> i64 {
    let ab = a.wrapping_mul(b);
    // The 64-bit form: add half, less one for a negative product, then shift.
    ab.wrapping_add(0x8000 + (ab >> 63)) >> 16
}

/// `FT_MulFix` on the 32-bit values of the charstring interpreter.
pub fn mul_fix32(a: i32, b: i32) -> i32 {
    mul_fix(i64::from(a), i64::from(b)) as i32
}

/// `FT_DivFix`: `a * 0x10000 / b`, rounded to nearest; `0x7FFFFFFF` with the
/// sign of the operands when `b` is zero.
pub fn div_fix(a: i64, b: i64) -> i64 {
    let negative = (a < 0) != (b < 0);
    let a = a.unsigned_abs();
    let b = b.unsigned_abs();
    let q = a.wrapping_shl(16).wrapping_add(b >> 1).checked_div(b).unwrap_or(0x7FFF_FFFF);
    if negative { (q as i64).wrapping_neg() } else { q as i64 }
}

/// `FT_DivFix` on 32-bit values.
pub fn div_fix32(a: i32, b: i32) -> i32 {
    div_fix(i64::from(a), i64::from(b)) as i32
}

/// `FT_MulDiv`: `a * b / c`, rounded to nearest; `0x7FFFFFFF` with the sign of
/// the operands when `c` is zero.
pub fn mul_div(a: i64, b: i64, c: i64) -> i64 {
    let negative = ((a < 0) != (b < 0)) != (c < 0);
    let a = a.unsigned_abs();
    let b = b.unsigned_abs();
    let c = c.unsigned_abs();
    let d = a.wrapping_mul(b).wrapping_add(c >> 1).checked_div(c).unwrap_or(0x7FFF_FFFF);
    if negative { (d as i64).wrapping_neg() } else { d as i64 }
}

/// `FT_RoundFix`: to the nearest integer, kept in 16.16.
pub fn round_fix(a: i64) -> i64 {
    a.wrapping_add(0x8000 - i64::from(a < 0)) & !0xFFFF
}

/// `FIXED_TO_INT`: a 16.16 value rounded to an integer.
pub fn fixed_to_int(a: i64) -> i64 {
    round_fix(a) >> 16
}

/// `FT_MSB`: the index of the highest set bit; 0 for 0.
fn msb(v: u32) -> i32 {
    if v == 0 { 0 } else { 31 - v.leading_zeros() as i32 }
}

/// `FT_Vector_NormLen`: scales the vector to length 0x10000 in place and
/// returns the length it had. Works on the low 32 bits, as FreeType does.
pub fn vector_norm_len(vx: &mut i64, vy: &mut i64) -> u32 {
    let x_ = *vx as i32;
    let y_ = *vy as i32;
    let mut x = x_ as u32;
    let mut y = y_ as u32;
    let mut sx = 1i64;
    let mut sy = 1i64;
    if x_ < 0 {
        x = 0u32.wrapping_sub(x);
        sx = -1;
    }
    if y_ < 0 {
        y = 0u32.wrapping_sub(y);
        sy = -1;
    }

    // Trivial cases.
    if x == 0 {
        if y > 0 {
            *vy = sy * 0x10000;
        }
        return y;
    } else if y == 0 {
        *vx = sx * 0x10000;
        return x;
    }

    // Estimate the length and prenormalize by shifting so that the new
    // approximate length is between 2/3 and 4/3.
    let mut l = if x > y { x.wrapping_add(y >> 1) } else { y.wrapping_add(x >> 1) };
    let mut shift = 31 - msb(l);
    shift -= 15 + i32::from(l >= (0xAAAA_AAAAu32 >> shift));

    if shift > 0 {
        x <<= shift;
        y <<= shift;
        // Re-estimate the length for tiny vectors.
        l = if x > y { x.wrapping_add(y >> 1) } else { y.wrapping_add(x >> 1) };
    } else {
        x >>= -shift;
        y >>= -shift;
        l >>= -shift;
    }

    // Lower linear approximation for reciprocal length minus one.
    let mut b: i32 = 0x10000i32.wrapping_sub(l as i32);
    let x_ = x as i32;
    let y_ = y as i32;
    let mut u: u32;
    let mut v: u32;

    // Newton's iterations.
    loop {
        u = x_.wrapping_add(x_.wrapping_mul(b) >> 16) as u32;
        v = y_.wrapping_add(y_.wrapping_mul(b) >> 16) as u32;

        // The normalized squared length approaches 2^32; converting to signed
        // gives the difference with 2^32 even if the expression wraps.
        let mut z: i32 = (u.wrapping_mul(u).wrapping_add(v.wrapping_mul(v)) as i32).wrapping_neg() / 0x200;
        z = z.wrapping_mul((0x10000i32.wrapping_add(b)) >> 8) / 0x10000;
        b = b.wrapping_add(z);
        if z <= 0 {
            break;
        }
    }

    *vx = if sx < 0 { -i64::from(u) } else { i64::from(u) };
    *vy = if sy < 0 { -i64::from(v) } else { i64::from(v) };

    // Conversion to signed helps to recover from a likely wrap-around in the
    // prenormalized length.
    let mut l = 0x10000i32.wrapping_add((u.wrapping_mul(x).wrapping_add(v.wrapping_mul(y)) as i32) / 0x10000) as u32;
    if shift > 0 {
        l = l.wrapping_add(1 << (shift - 1)) >> shift;
    } else {
        l <<= -shift;
    }
    l
}

/// `FT_Hypot`: the length of a vector, by FreeType's CORDIC rotation.
pub fn hypot(x: i64, y: i64) -> i64 {
    const TRIG_SCALE: u64 = 0xDBD9_5B16;
    const TRIG_SAFE_MSB: i32 = 29;
    const TRIG_MAX_ITERS: i32 = 23;

    if x == 0 {
        return y.wrapping_abs();
    }
    if y == 0 {
        return x.wrapping_abs();
    }

    // ft_trig_prenorm
    let mut shift = msb((x.wrapping_abs() | y.wrapping_abs()) as u32);
    let (mut vx, mut vy);
    if shift <= TRIG_SAFE_MSB {
        shift = TRIG_SAFE_MSB - shift;
        vx = ((x as u64) << shift) as i64;
        vy = ((y as u64) << shift) as i64;
    } else {
        shift -= TRIG_SAFE_MSB;
        vx = x >> shift;
        vy = y >> shift;
        shift = -shift;
    }

    // ft_trig_pseudo_polarize: get the vector into the [-PI/4, PI/4] sector,
    // then rotate it onto the x axis; only the length is wanted here.
    if vy > vx {
        if vy > -vx {
            let t = vy;
            vy = -vx;
            vx = t;
        } else {
            vx = -vx;
            vy = -vy;
        }
    } else if vy < -vx {
        let t = -vy;
        vy = vx;
        vx = t;
    }
    let mut b = 1i64;
    for i in 1..TRIG_MAX_ITERS {
        if vy > 0 {
            let t = vx + ((vy + b) >> i);
            vy -= (vx + b) >> i;
            vx = t;
        } else {
            let t = vx - ((vy + b) >> i);
            vy += (vx + b) >> i;
            vx = t;
        }
        b <<= 1;
    }

    // ft_trig_downscale: multiply by the CORDIC shrink factor.
    let negative = vx < 0;
    let val = ((vx.unsigned_abs().wrapping_mul(TRIG_SCALE).wrapping_add(0x4000_0000)) >> 32) as i64;
    let vx = if negative { -val } else { val };

    if shift > 0 {
        return (vx + (1i64 << (shift - 1))) >> shift;
    }
    i64::from((vx as u32) << (-shift))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mul_fix_rounds_half_away_from_zero() {
        assert_eq!(mul_fix(1, 0x8000), 1);
        assert_eq!(mul_fix(-1, 0x8000), -1);
        assert_eq!(mul_fix(1, 0x7FFF), 0);
        assert_eq!(mul_fix(-1, 0x7FFF), 0);
        assert_eq!(mul_fix(1000, 0x10000), 1000);
        assert_eq!(mul_fix(3, 0x18000), 5); // 4.5 rounds up
        assert_eq!(mul_fix(-3, 0x18000), -5);
    }

    #[test]
    fn div_and_mul_div() {
        assert_eq!(div_fix(1, 2), 0x8000);
        assert_eq!(div_fix(-1, 2), -0x8000);
        assert_eq!(div_fix(1, 0), 0x7FFF_FFFF);
        assert_eq!(div_fix(-1, 0), -0x7FFF_FFFF);
        assert_eq!(div_fix(64 * 64, 1000), 268_435);
        assert_eq!(mul_div(7, 3, 2), 11); // 10.5 rounds up
        assert_eq!(mul_div(-7, 3, 2), -11);
        assert_eq!(mul_div(1, 1, 0), 0x7FFF_FFFF);
    }

    #[test]
    fn rounding() {
        assert_eq!(fixed_to_int(0x18000), 2);
        assert_eq!(fixed_to_int(0x17FFF), 1);
        assert_eq!(fixed_to_int(-0x18000), -2);
        assert_eq!(fixed_to_int(-0x17FFF), -1);
    }

    #[test]
    fn norm_len() {
        let (mut x, mut y) = (300, 400);
        assert_eq!(vector_norm_len(&mut x, &mut y), 500);
        assert!((x - 39322).abs() <= 2, "{x}");
        assert!((y - 52429).abs() <= 2, "{y}");
        let (mut x, mut y) = (0, -7);
        assert_eq!(vector_norm_len(&mut x, &mut y), 7);
        assert_eq!((x, y), (0, -0x10000));
        let (mut x, mut y) = (0, 0);
        assert_eq!(vector_norm_len(&mut x, &mut y), 0);
    }

    #[test]
    fn hypot_is_close() {
        assert_eq!(hypot(0, -5), 5);
        assert_eq!(hypot(7, 0), 7);
        let h = hypot(0x10000 * 3, 0x10000 * 4);
        assert!((h - 0x10000 * 5).abs() <= 4, "{h}");
    }
}
