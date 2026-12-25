// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_arith_decoder.cpp,
// jbig2_arith_decoder.h

use crate::bit_stream::BitStream;

/// `JBig2ArithCtx::JBig2ArithQe`: one row of the probability estimation table.
#[derive(Debug, Clone, Copy)]
pub struct ArithQe {
    pub qe: u16,
    pub nmps: u8,
    pub nlps: u8,
    pub switch: bool,
}

const fn qe(qe: u16, nmps: u8, nlps: u8, switch: bool) -> ArithQe {
    ArithQe {
        qe,
        nmps,
        nlps,
        switch,
    }
}

/// `kQeTable`
#[rustfmt::skip]
pub(crate) const QE_TABLE: [ArithQe; 47] = [
    qe(0x5601, 1, 1, true),    qe(0x3401, 2, 6, false),   qe(0x1801, 3, 9, false),
    qe(0x0AC1, 4, 12, false),  qe(0x0521, 5, 29, false),  qe(0x0221, 38, 33, false),
    qe(0x5601, 7, 6, true),    qe(0x5401, 8, 14, false),  qe(0x4801, 9, 14, false),
    qe(0x3801, 10, 14, false), qe(0x3001, 11, 17, false), qe(0x2401, 12, 18, false),
    qe(0x1C01, 13, 20, false), qe(0x1601, 29, 21, false), qe(0x5601, 15, 14, true),
    qe(0x5401, 16, 14, false), qe(0x5101, 17, 15, false), qe(0x4801, 18, 16, false),
    qe(0x3801, 19, 17, false), qe(0x3401, 20, 18, false), qe(0x3001, 21, 19, false),
    qe(0x2801, 22, 19, false), qe(0x2401, 23, 20, false), qe(0x2201, 24, 21, false),
    qe(0x1C01, 25, 22, false), qe(0x1801, 26, 23, false), qe(0x1601, 27, 24, false),
    qe(0x1401, 28, 25, false), qe(0x1201, 29, 26, false), qe(0x1101, 30, 27, false),
    qe(0x0AC1, 31, 28, false), qe(0x09C1, 32, 29, false), qe(0x08A1, 33, 30, false),
    qe(0x0521, 34, 31, false), qe(0x0441, 35, 32, false), qe(0x02A1, 36, 33, false),
    qe(0x0221, 37, 34, false), qe(0x0141, 38, 35, false), qe(0x0111, 39, 36, false),
    qe(0x0085, 40, 37, false), qe(0x0049, 41, 38, false), qe(0x0025, 42, 39, false),
    qe(0x0015, 43, 40, false), qe(0x0009, 44, 41, false), qe(0x0005, 45, 42, false),
    qe(0x0001, 45, 43, false), qe(0x5601, 46, 46, false),
];

/// `kDefaultAValue`
const DEFAULT_A_VALUE: u32 = 0x8000;

/// `JBig2ArithCtx`: the state of one context of the arithmetic decoder, the
/// more probable symbol and the index into the probability table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ArithCtx {
    mps: bool,
    i: u8,
}

impl ArithCtx {
    pub fn new() -> Self {
        Self::default()
    }

    /// `DecodeNLPS`
    pub fn decode_nlps(&mut self, qe: &ArithQe) -> i32 {
        let d = !self.mps;
        if qe.switch {
            self.mps = !self.mps;
        }
        self.i = qe.nlps;
        debug_assert!((self.i as usize) < QE_TABLE.len());
        i32::from(d)
    }

    /// `DecodeNMPS`
    pub fn decode_nmps(&mut self, qe: &ArithQe) -> i32 {
        self.i = qe.nmps;
        debug_assert!((self.i as usize) < QE_TABLE.len());
        self.mps() as i32
    }

    /// `MPS`
    pub fn mps(&self) -> u32 {
        u32::from(self.mps)
    }

    /// `I`
    pub fn i(&self) -> u8 {
        self.i
    }
}

/// `CJBig2_ArithDecoder`: the MQ decoder of Annex E. It reads from the stream
/// it was made on for as long as it lives.
pub struct ArithDecoder<'s, 'a> {
    complete: bool,
    b: u8,
    c: u32,
    a: u32,
    ct: u32,
    stream: &'s mut BitStream<'a>,
}

impl<'s, 'a> ArithDecoder<'s, 'a> {
    pub fn new(stream: &'s mut BitStream<'a>) -> Self {
        let b = stream.get_cur_byte_arith();
        let mut decoder = Self {
            complete: false,
            b,
            c: (u32::from(b) ^ 0xff) << 16,
            a: 0,
            ct: 0,
            stream,
        };
        decoder.byte_in();
        decoder.c <<= 7;
        decoder.ct = decoder.ct.wrapping_sub(7);
        decoder.a = DEFAULT_A_VALUE;
        decoder
    }

    /// `Decode`
    pub fn decode(&mut self, cx: &mut ArithCtx) -> i32 {
        // The table index only ever comes out of the table itself.
        let qe = &QE_TABLE[cx.i() as usize];
        // All the arithmetic on `a` and `c` is `unsigned int` in C++ and wraps.
        self.a = self.a.wrapping_sub(u32::from(qe.qe));
        if (self.c >> 16) < self.a {
            if self.a & DEFAULT_A_VALUE != 0 {
                return cx.mps() as i32;
            }
            let d = if self.a < u32::from(qe.qe) {
                cx.decode_nlps(qe)
            } else {
                cx.decode_nmps(qe)
            };
            self.read_value_a();
            return d;
        }

        self.c = self.c.wrapping_sub(self.a << 16);
        let d = if self.a < u32::from(qe.qe) {
            cx.decode_nmps(qe)
        } else {
            cx.decode_nlps(qe)
        };
        self.a = u32::from(qe.qe);
        self.read_value_a();
        d
    }

    /// `DecodeMpsRun`: decodes `count` symbols with `cx` at once, if all of
    /// them produce `cx`'s more probable symbol without renormalization.
    pub fn decode_mps_run(&mut self, cx: &ArithCtx, count: u32) -> bool {
        let a = i64::from(self.a) - i64::from(count) * i64::from(QE_TABLE[cx.i() as usize].qe);
        if a < i64::from(DEFAULT_A_VALUE) || a <= i64::from(self.c >> 16) {
            return false;
        }
        self.a = a as u32;
        true
    }

    /// `IsComplete`: whether the decoder has run past the end of its stream.
    pub fn is_complete(&self) -> bool {
        self.complete
    }

    /// Gives the stream back, for what follows the arithmetically coded data.
    pub fn stream(&mut self) -> &mut BitStream<'a> {
        self.stream
    }

    /// `BYTEIN`
    fn byte_in(&mut self) {
        if self.b == 0xff {
            let b1 = self.stream.get_next_byte_arith();
            if b1 > 0x8f {
                self.ct = 8;
            } else {
                self.stream.inc_byte_idx();
                self.b = b1;
                self.c = self
                    .c
                    .wrapping_add(0xfe00)
                    .wrapping_sub(u32::from(self.b) << 9);
                self.ct = 7;
            }
        } else {
            self.stream.inc_byte_idx();
            self.b = self.stream.get_cur_byte_arith();
            self.c = self
                .c
                .wrapping_add(0xff00)
                .wrapping_sub(u32::from(self.b) << 8);
            self.ct = 8;
        }

        if !self.stream.is_in_bounds() {
            self.complete = true;
        }
    }

    /// `ReadValueA`
    fn read_value_a(&mut self) {
        loop {
            if self.ct == 0 {
                self.byte_in();
            }
            self.a <<= 1;
            self.c <<= 1;
            self.ct = self.ct.wrapping_sub(1);
            if self.a & DEFAULT_A_VALUE != 0 {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file. The reference here is the test
    // sequence of ITU-T T.88 Annex H.2, which every MQ decoder has to decode
    // into the same 256 bits with a single context.
    use super::*;

    const H2_ENCODED: [u8; 30] = [
        0x84, 0xC7, 0x3B, 0xFC, 0xE1, 0xA1, 0x43, 0x04, 0x02, 0x20, 0x00, 0x00, 0x41, 0x0D, 0xBB,
        0x86, 0xF4, 0x31, 0x7F, 0xFF, 0x88, 0xFF, 0x37, 0x47, 0x1A, 0xDB, 0x6A, 0xDF, 0xFF, 0xAC,
    ];
    const H2_DECODED: [u8; 32] = [
        0x00, 0x02, 0x00, 0x51, 0x00, 0x00, 0x00, 0xC0, 0x03, 0x52, 0x87, 0x2A, 0xAA, 0xAA, 0xAA,
        0xAA, 0x82, 0xC0, 0x20, 0x00, 0xFC, 0xD7, 0x9E, 0xF6, 0xBF, 0x7F, 0xED, 0x90, 0x4F, 0x46,
        0xA3, 0xBF,
    ];

    #[test]
    fn qe_table_is_closed() {
        for row in &QE_TABLE {
            assert!((row.nmps as usize) < QE_TABLE.len());
            assert!((row.nlps as usize) < QE_TABLE.len());
        }
    }

    #[test]
    fn annex_h2_sequence() {
        let mut stream = BitStream::new(&H2_ENCODED, 0);
        let mut decoder = ArithDecoder::new(&mut stream);
        let mut cx = ArithCtx::new();
        let mut out = [0u8; 32];
        for byte in &mut out {
            for k in (0..8).rev() {
                *byte |= (decoder.decode(&mut cx) as u8) << k;
            }
        }
        assert_eq!(out, H2_DECODED);
    }

    #[test]
    fn empty_stream_is_complete_and_keeps_decoding() {
        let mut stream = BitStream::new(&[], 0);
        let mut decoder = ArithDecoder::new(&mut stream);
        assert!(decoder.is_complete());
        let mut cx = ArithCtx::new();
        // Must neither panic nor hang, whatever it returns.
        for _ in 0..10_000 {
            let d = decoder.decode(&mut cx);
            assert!(d == 0 || d == 1);
        }
    }

    #[test]
    fn round_trip_with_encoder() {
        use crate::test_support::{EncCtx, MqEncoder, Rng};

        // Bits of several probabilities, spread over a few contexts, through
        // the encoder of Annex E.2 and back.
        for seed in 0..20u64 {
            let mut rng = Rng::new(seed);
            let count = 1 + rng.below(3000) as usize;
            let symbols: Vec<(usize, u32)> = (0..count)
                .map(|_| {
                    let cx = rng.below(4) as usize;
                    // Context 0 is fair, the others ever more one-sided.
                    let d = u32::from(rng.below(1 << (cx * 2)) == 0);
                    (cx, d)
                })
                .collect();
            let mut enc_contexts = [EncCtx::default(); 4];
            let mut encoder = MqEncoder::new();
            for &(cx, d) in &symbols {
                encoder.encode(&mut enc_contexts[cx], d);
            }
            let data = encoder.flush();
            assert_eq!(&data[data.len() - 2..], [0xff, 0xac]);

            let mut stream = BitStream::new(&data, 0);
            let mut decoder = ArithDecoder::new(&mut stream);
            let mut contexts = [ArithCtx::new(); 4];
            for (n, &(cx, d)) in symbols.iter().enumerate() {
                assert_eq!(
                    decoder.decode(&mut contexts[cx]),
                    d as i32,
                    "seed {seed} symbol {n}"
                );
            }
        }
    }

    #[test]
    fn mps_run_matches_single_decodes() {
        use crate::test_support::{EncCtx, MqEncoder, Rng};

        // Decode the same data twice: once bit by bit, once taking runs of
        // eight where the decoder allows it. Both must see the same symbols
        // and end in the same state.
        let mut rng = Rng::new(7);
        let symbols: Vec<u32> = (0..4000).map(|_| u32::from(rng.below(200) == 0)).collect();
        let mut enc_context = EncCtx::default();
        let mut encoder = MqEncoder::new();
        for &d in &symbols {
            encoder.encode(&mut enc_context, d);
        }
        let data = encoder.flush();

        let mut stream1 = BitStream::new(&data, 0);
        let mut single = ArithDecoder::new(&mut stream1);
        let mut cx1 = ArithCtx::new();
        let mut bits1 = Vec::new();
        for _ in 0..symbols.len() {
            bits1.push(single.decode(&mut cx1) as u32);
        }
        assert_eq!(bits1, symbols);

        let mut stream2 = BitStream::new(&data, 0);
        let mut runs = ArithDecoder::new(&mut stream2);
        let mut cx2 = ArithCtx::new();
        let mut bits2 = Vec::new();
        let mut taken = 0;
        while bits2.len() < symbols.len() {
            if bits2.len() + 8 <= symbols.len() && runs.decode_mps_run(&cx2, 8) {
                taken += 1;
                bits2.extend(std::iter::repeat_n(cx2.mps(), 8));
            } else {
                bits2.push(runs.decode(&mut cx2) as u32);
            }
        }
        assert!(taken > 100, "only {taken} runs were taken");
        assert_eq!(bits1, bits2);
        assert_eq!(cx1, cx2);
        assert_eq!((single.a, single.c, single.ct), (runs.a, runs.c, runs.ct));
    }
}
