// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/dib/cfx_cmyk_to_srgb.cpp, cfx_cmyk_to_srgb.h

//! Adobe's CMYK to sRGB: a table of 9 steps for each of cyan, magenta,
//! yellow and black, and a linear interpolation between an entry and its
//! four neighbours, in 8.8 fixed point.
//!
//! The table is in `cmyk_to_srgb/table.rs`, which a script makes from the
//! C++ source (`tests/data/cmyk/gen_cmyk_table.py`).

mod table;

use super::fx_dib::RgbStruct;
use table::CMYK;

/// `IndexFromCMYK`
#[inline]
const fn index_from_cmyk(c: i32, m: i32, y: i32, k: i32) -> usize {
    (9 * 9 * 9 * c + 9 * 9 * m + 9 * y + k) as usize
}

/// The other end of the interpolation of one component: `fix >> 13`, or its
/// neighbour when that is `index` itself.
#[inline]
const fn neighbour_index(fix: i32, index: i32) -> i32 {
    let index1 = fix >> 13;
    if index1 == index {
        if index1 == 8 { index1 - 1 } else { index1 + 1 }
    } else {
        index1
    }
}

/// `fxge::AdobeCmykToStandardRgb`
pub fn adobe_cmyk_to_standard_rgb(c: u8, m: u8, y: u8, k: u8) -> RgbStruct<u8> {
    let fix_c = i32::from(c) << 8;
    let fix_m = i32::from(m) << 8;
    let fix_y = i32::from(y) << 8;
    let fix_k = i32::from(k) << 8;
    let c_index = (fix_c + 4096) >> 13;
    let m_index = (fix_m + 4096) >> 13;
    let y_index = (fix_y + 4096) >> 13;
    let k_index = (fix_k + 4096) >> 13;
    let start_rgb = CMYK[index_from_cmyk(c_index, m_index, y_index, k_index)];
    let start = [
        i32::from(start_rgb[0]),
        i32::from(start_rgb[1]),
        i32::from(start_rgb[2]),
    ];
    let mut fix_r = start[0] << 8;
    let mut fix_g = start[1] << 8;
    let mut fix_b = start[2] << 8;
    let c1_index = neighbour_index(fix_c, c_index);
    let m1_index = neighbour_index(fix_m, m_index);
    let y1_index = neighbour_index(fix_y, y_index);
    let k1_index = neighbour_index(fix_k, k_index);

    let mut add = |other: [u8; 3], rate: i32| {
        fix_r += (start[0] - i32::from(other[0])) * rate / 32;
        fix_g += (start[1] - i32::from(other[1])) * rate / 32;
        fix_b += (start[2] - i32::from(other[2])) * rate / 32;
    };

    let c1_rgb = CMYK[index_from_cmyk(c1_index, m_index, y_index, k_index)];
    let c_rate = (fix_c - (c_index << 13)) * (c_index - c1_index);
    add(c1_rgb, c_rate);

    let m1_rgb = CMYK[index_from_cmyk(c_index, m1_index, y_index, k_index)];
    let m_rate = (fix_m - (m_index << 13)) * (m_index - m1_index);
    add(m1_rgb, m_rate);

    let y1_rgb = CMYK[index_from_cmyk(c_index, m_index, y1_index, k_index)];
    let y_rate = (fix_y - (y_index << 13)) * (y_index - y1_index);
    add(y1_rgb, y_rate);

    let k1_rgb = CMYK[index_from_cmyk(c_index, m_index, y_index, k1_index)];
    let k_rate = (fix_k - (k_index << 13)) * (k_index - k1_index);
    add(k1_rgb, k_rate);

    let fix_r = fix_r.max(0) >> 8;
    let fix_g = fix_g.max(0) >> 8;
    let fix_b = fix_b.max(0) >> 8;

    // static_cast<uint8_t>: what is over 255 loses its high bits.
    RgbStruct {
        red: fix_r as u8,
        green: fix_g as u8,
        blue: fix_b as u8,
    }
}

/// `fxge::AdobeCmykToStandardRgbF`
pub fn adobe_cmyk_to_standard_rgb_f(c: f32, m: f32, y: f32, k: f32) -> RgbStruct<f32> {
    // Convert to uint8_t with round-to-nearest. The 'magic' value of
    // 0.49999997f, the float that precedes 0.5f, was chosen because it gives
    // identical results to FXSYS_roundf(). Using the constant 0.5f gives
    // different results (1 instead of 0) for one value, 0.0019607842. That
    // value is close to the cusp but zero is the correct answer, and getting
    // the same answer as before is desirable.
    const ROUNDING_OFFSET: f32 = 0.49999997;
    // `uint8_t c1 = static_cast<int>(...)`: to int, of which the low byte is
    // kept. (A float that no int holds is undefined in the original; here it
    // is the nearest int, and 0 for a NaN.)
    let to_byte = |v: f32| (v * 255.0 + ROUNDING_OFFSET) as i32 as u8;
    let c1 = to_byte(c);
    let m1 = to_byte(m);
    let y1 = to_byte(y);
    let k1 = to_byte(k);

    let int_results = adobe_cmyk_to_standard_rgb(c1, m1, y1, k1);
    // Multiply by a constant rather than dividing because division is much
    // more expensive.
    const TO_FLOAT: f32 = 1.0 / 255.0;
    RgbStruct {
        red: f32::from(int_results.red) * TO_FLOAT,
        green: f32::from(int_results.green) * TO_FLOAT,
        blue: f32::from(int_results.blue) * TO_FLOAT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fxcrt::system::fxsys_roundf;

    /// `TEST(fxge, CMYKRounding)`. The original only runs the function, for
    /// its DCHECKs that the rounding agrees with `FXSYS_roundf`; they are
    /// asserted here.
    #[test]
    fn cmyk_rounding() {
        // Testing all floats from 0.0 to 1.0 takes long, so just test the
        // known-dangerous range.
        const START_VALUE: f32 = 0.001;
        const END_VALUE: f32 = 0.003;
        const ROUNDING_OFFSET: f32 = 0.49999997;
        // Iterate through floats by incrementing the representation, as
        // discussed in
        // https://randomascii.wordpress.com/2012/01/23/stupid-float-tricks-2/
        let mut bits = START_VALUE.to_bits();
        let mut count = 0u32;
        loop {
            let f = f32::from_bits(bits);
            if f >= END_VALUE {
                break;
            }
            let byte = (f * 255.0 + ROUNDING_OFFSET) as i32;
            assert_eq!(byte, fxsys_roundf(f * 255.0), "{f}");
            let rgb = adobe_cmyk_to_standard_rgb_f(f, f, f, f);
            let expected =
                adobe_cmyk_to_standard_rgb(byte as u8, byte as u8, byte as u8, byte as u8);
            assert_eq!(rgb.red, f32::from(expected.red) * (1.0 / 255.0));
            bits += 1;
            count += 1;
        }
        assert!(count > 1_000_000);
        // Check various other 'special' numbers.
        let rgb = adobe_cmyk_to_standard_rgb_f(0.0, 0.25, 0.5, 1.0);
        let expected = adobe_cmyk_to_standard_rgb(0, 64, 128, 255);
        assert_eq!(rgb.red, f32::from(expected.red) * (1.0 / 255.0));
        assert_eq!(rgb.green, f32::from(expected.green) * (1.0 / 255.0));
        assert_eq!(rgb.blue, f32::from(expected.blue) * (1.0 / 255.0));
    }

    #[test]
    fn corners_of_the_table() {
        assert_eq!(
            RgbStruct {
                red: 255,
                green: 255,
                blue: 255
            },
            adobe_cmyk_to_standard_rgb(0, 0, 0, 0)
        );
        assert_eq!(
            RgbStruct {
                red: 0,
                green: 0,
                blue: 0
            },
            adobe_cmyk_to_standard_rgb(255, 255, 255, 255)
        );
        // The first entries of the table: black from 0 in steps of 32.
        assert_eq!(
            RgbStruct {
                red: 225,
                green: 226,
                blue: 228
            },
            adobe_cmyk_to_standard_rgb(0, 0, 0, 32)
        );
        assert_eq!(
            RgbStruct {
                red: 69,
                green: 70,
                blue: 71
            },
            adobe_cmyk_to_standard_rgb(0, 0, 0, 224)
        );
        // 255 is not on a step: it is one 32nd short of the last one.
        assert_eq!(
            RgbStruct {
                red: 35,
                green: 31,
                blue: 32
            },
            adobe_cmyk_to_standard_rgb(0, 0, 0, 255)
        );
    }

    /// A cheap guard on the generated table: its size, and the sum of its
    /// 19683 bytes as counted in the C++ source. The table is compared with
    /// the source entry by entry by `gen_cmyk_table.py --check`, and every
    /// entry is behind the exhaustive digest of `tests/cmyk_reference.rs`.
    #[test]
    fn table_is_the_original() {
        assert_eq!(9 * 9 * 9 * 9, CMYK.len());
        let sum: u64 = CMYK.iter().flatten().map(|&v| u64::from(v)).sum();
        assert_eq!(1_376_585, sum);
    }
}
