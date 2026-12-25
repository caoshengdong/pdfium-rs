// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_arith_int_decoder.cpp,
// jbig2_arith_int_decoder.h

use crate::arith_decoder::{ArithCtx, ArithDecoder};

fn shift_or(val: i32, bitwise_or_val: i32) -> i32 {
    // The shift wraps for the values an IAID decoder with a long code length
    // can reach; C++ leaves that undefined.
    val.wrapping_shl(1) | bitwise_or_val
}

struct ArithIntDecodeData {
    need_bits: i32,
    value: i32,
}

/// `kArithIntDecodeData`
const ARITH_INT_DECODE_DATA: [ArithIntDecodeData; 6] = [
    ArithIntDecodeData {
        need_bits: 2,
        value: 0,
    },
    ArithIntDecodeData {
        need_bits: 4,
        value: 4,
    },
    ArithIntDecodeData {
        need_bits: 6,
        value: 20,
    },
    ArithIntDecodeData {
        need_bits: 8,
        value: 84,
    },
    ArithIntDecodeData {
        need_bits: 12,
        value: 340,
    },
    ArithIntDecodeData {
        need_bits: 32,
        value: 4436,
    },
];

/// `RecursiveDecode`, as the loop it amounts to: reads the prefix that says
/// how many bits the value has.
fn recursive_decode(
    decoder: &mut ArithDecoder,
    context: &mut [ArithCtx],
    prev: &mut i32,
    mut depth: usize,
) -> usize {
    const DEPTH_END: usize = ARITH_INT_DECODE_DATA.len() - 1;
    while depth != DEPTH_END {
        // `prev` is below 64 here: at most six bits have been shifted in.
        let d = decoder.decode(&mut context[*prev as usize]);
        *prev = shift_or(*prev, d);
        if d == 0 {
            return depth;
        }
        depth += 1;
    }
    DEPTH_END
}

/// `CJBig2_ArithIntDecoder`: the integer decoding procedure of Annex A.2,
/// with its 512 contexts.
pub struct ArithIntDecoder {
    iax: Vec<ArithCtx>,
}

impl Default for ArithIntDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl ArithIntDecoder {
    pub fn new() -> Self {
        Self {
            iax: vec![ArithCtx::new(); 512],
        }
    }

    /// `Decode`: `None` is the out-of-band value (and a value that does not
    /// fit in an `int`). Where the C++ caller ignores the return value and
    /// uses the result all the same, that result is 0: `unwrap_or(0)`.
    pub fn decode(&mut self, arith_decoder: &mut ArithDecoder) -> Option<i32> {
        // This decoding algorithm is explained in "Annex A - Arithmetic Integer
        // Decoding Procedure" on page 113 of the JBIG2 specification (ISO/IEC FCD
        // 14492).
        let mut prev: i32 = 1;
        let s = arith_decoder.decode(&mut self.iax[prev as usize]);
        prev = shift_or(prev, s);

        let decode_data_index = recursive_decode(arith_decoder, &mut self.iax, &mut prev, 0);

        let mut temp: i32 = 0;
        for _ in 0..ARITH_INT_DECODE_DATA[decode_data_index].need_bits {
            // `prev` stays below 512: it is folded back as soon as it
            // reaches 256.
            let d = arith_decoder.decode(&mut self.iax[prev as usize]);
            prev = shift_or(prev, d);
            if prev >= 256 {
                prev = (prev & 511) | 256;
            }
            // With 32 bits the top one ends up in the sign, as in C++.
            temp = shift_or(temp, d);
        }

        // Value does not fit in int.
        let mut value = ARITH_INT_DECODE_DATA[decode_data_index]
            .value
            .checked_add(temp)?;

        if s == 1 && value > 0 {
            value = -value;
        }

        if s == 1 && value == 0 {
            return None;
        }
        Some(value)
    }
}

/// `CJBig2_ArithIaidDecoder`: the symbol ID decoding procedure of Annex A.3.
pub struct ArithIaidDecoder {
    iaid: Vec<ArithCtx>,
    sbsymcodelen: u8,
}

impl ArithIaidDecoder {
    /// `sbsymcodelen` comes from `CeilLog2` of a symbol count that the caller
    /// has limited, so it stays far below the 31 this caps it at to keep the
    /// allocation and the shifts defined.
    pub fn new(sbsymcodelen: u8) -> Self {
        let sbsymcodelen = sbsymcodelen.min(31);
        Self {
            iaid: vec![ArithCtx::new(); 1usize << sbsymcodelen],
            sbsymcodelen,
        }
    }

    /// `Decode`
    pub fn decode(&mut self, arith_decoder: &mut ArithDecoder) -> u32 {
        let mut prev: i32 = 1;
        for _ in 0..self.sbsymcodelen {
            // `prev` has fewer bits than the code length here, so it is in
            // range; `get_mut` only guards the capped case.
            let Some(cx) = self.iaid.get_mut(prev as usize) else {
                break;
            };
            let d = arith_decoder.decode(cx);
            prev = shift_or(prev, d);
        }
        (prev as u32).wrapping_sub(1u32 << self.sbsymcodelen)
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;
    use crate::bit_stream::BitStream;

    #[test]
    fn decode_data_table() {
        // Each row starts where the one before ends: Table A.1.
        let mut low = 0i64;
        for row in &ARITH_INT_DECODE_DATA {
            assert_eq!(i64::from(row.value), low);
            low += 1i64 << row.need_bits;
        }
    }

    #[test]
    fn exhausted_stream_does_not_panic() {
        let mut stream = BitStream::new(&[], 0);
        let mut decoder = ArithDecoder::new(&mut stream);
        let mut int_decoder = ArithIntDecoder::new();
        let mut iaid = ArithIaidDecoder::new(7);
        for _ in 0..2000 {
            let _ = int_decoder.decode(&mut decoder);
            assert!(iaid.decode(&mut decoder) < 128);
        }
    }

    #[test]
    fn iaid_code_length_zero() {
        let data = [0x12u8, 0x34, 0x56];
        let mut stream = BitStream::new(&data, 0);
        let mut decoder = ArithDecoder::new(&mut stream);
        let mut iaid = ArithIaidDecoder::new(0);
        assert_eq!(iaid.decode(&mut decoder), 0);
    }

    #[test]
    fn round_trip_with_encoder() {
        use crate::test_support::{IntEncoder, MqEncoder, Rng};

        // Values from every row of Table A.1, both signs, and OOB, through
        // the encoding procedure of Annex A.2 and back.
        let mut values: Vec<Option<i32>> = vec![
            Some(0),
            None,
            Some(1),
            Some(-1),
            Some(3),
            Some(-3),
            Some(4),
            Some(-4),
            Some(19),
            Some(20),
            Some(-83),
            Some(84),
            Some(339),
            Some(-340),
            Some(4435),
            Some(4436),
            Some(-4436),
            Some(65535),
            Some(1_000_000_000),
            Some(-2_000_000_000),
            Some(i32::MAX),
            Some(-i32::MAX),
            None,
            None,
            Some(0),
        ];
        let mut rng = Rng::new(3);
        for _ in 0..3000 {
            let bits = rng.below(14);
            let magnitude = (rng.next_u32() & ((1 << bits) - 1)) as i32;
            values.push(match rng.below(12) {
                0 => None,
                1..=5 => Some(-magnitude),
                _ => Some(magnitude),
            });
        }

        let mut int_encoder = IntEncoder::new();
        let mut encoder = MqEncoder::new();
        for &value in &values {
            int_encoder.encode(&mut encoder, value);
        }
        let data = encoder.flush();

        let mut stream = BitStream::new(&data, 0);
        let mut decoder = ArithDecoder::new(&mut stream);
        let mut int_decoder = ArithIntDecoder::new();
        for (n, &value) in values.iter().enumerate() {
            assert_eq!(int_decoder.decode(&mut decoder), value, "value {n}");
        }
    }

    #[test]
    fn magnitude_beyond_int32() {
        use crate::test_support::{EncCtx, MqEncoder};

        // The last row of Table A.1 has 32 value bits after 4436. Coded by
        // hand, the way the procedure walks its contexts.
        let decode = |value_bits: u32| {
            let mut contexts = vec![EncCtx::default(); 512];
            let mut encoder = MqEncoder::new();
            let mut prev: usize = 1;
            let bits = [0u32, 1, 1, 1, 1, 1]
                .into_iter()
                .chain((0..32).rev().map(|i| (value_bits >> i) & 1));
            for d in bits {
                encoder.encode(&mut contexts[prev], d);
                prev = if prev < 256 {
                    (prev << 1) | d as usize
                } else {
                    (((prev << 1) | d as usize) & 511) | 256
                };
            }
            let data = encoder.flush();
            let mut stream = BitStream::new(&data, 0);
            let mut decoder = ArithDecoder::new(&mut stream);
            ArithIntDecoder::new().decode(&mut decoder)
        };
        assert_eq!(decode(5), Some(4441));
        // A sum that does not fit an `int32_t` is no value, as in C++.
        assert_eq!(decode(0x7fff_ffff), None);
        // The value bits are gathered in an `int`, so 32 one bits are -1.
        assert_eq!(decode(0xffff_ffff), Some(4435));
    }

    #[test]
    fn iaid_round_trip_with_encoder() {
        use crate::test_support::{IaidEncoder, MqEncoder, Rng};

        for sbsymcodelen in [1u32, 2, 5, 9, 13] {
            let mut rng = Rng::new(u64::from(sbsymcodelen));
            let values: Vec<u32> = (0..500).map(|_| rng.below(1 << sbsymcodelen)).collect();
            let mut iaid_encoder = IaidEncoder::new(sbsymcodelen);
            let mut encoder = MqEncoder::new();
            for &value in &values {
                iaid_encoder.encode(&mut encoder, value);
            }
            let data = encoder.flush();

            let mut stream = BitStream::new(&data, 0);
            let mut decoder = ArithDecoder::new(&mut stream);
            let mut iaid = ArithIaidDecoder::new(sbsymcodelen as u8);
            for (n, &value) in values.iter().enumerate() {
                assert_eq!(
                    iaid.decode(&mut decoder),
                    value,
                    "length {sbsymcodelen} value {n}"
                );
            }
        }
    }
}
