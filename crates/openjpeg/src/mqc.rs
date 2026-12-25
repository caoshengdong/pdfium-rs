// The copyright in this software is being made available under the 2-clauses
// BSD License, included below. This software may be subject to other third
// party and contributor rights, including patent rights, and no such rights
// are granted under this license.
//
// Copyright (c) 2002-2014, Universite catholique de Louvain (UCL), Belgium
// Copyright (c) 2002-2014, Professor Benoit Macq
// Copyright (c) 2001-2003, David Janssens
// Copyright (c) 2002-2003, Yannick Verschueren
// Copyright (c) 2003-2007, Francois-Olivier Devaux
// Copyright (c) 2003-2014, Antonin Descampe
// Copyright (c) 2005, Herve Drolon, FreeImage Team
// Copyright (c) 2008, Jerome Fimes, Communications & Systemes <jerome.fimes@c-s.fr>
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice, this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS `AS IS'
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED.  IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Ported from PDFium: third_party/libopenjpeg/src/mqc.c
// Ported from PDFium: third_party/libopenjpeg/src/mqc_inl.h
// Ported from PDFium: third_party/libopenjpeg/src/mqc.h

//! The MQ decoder, and the raw decoder of the lazy mode.

/// `MQC_NUMCTXS`: the number of contexts.
pub(crate) const NUM_CONTEXTS: usize = 19;

/// `opj_mqc_state_t`: one state of a context. The next states are indices into
/// [`MQC_STATES`].
#[derive(Debug, Clone, Copy)]
struct State {
    /// The probability of the less probable symbol, up to 0x8000 for 0.75.
    qeval: u32,
    /// The more probable symbol.
    mps: u8,
    /// The next state after the more probable symbol.
    nmps: u8,
    /// The next state after the less probable symbol.
    nlps: u8,
}

const fn state(qeval: u32, mps: u8, nmps: u8, nlps: u8) -> State {
    State {
        qeval,
        mps,
        nmps,
        nlps,
    }
}

/// `mqc_states`: a state of ISO 15444-1 table C.2 at `2 * n + mps`.
static MQC_STATES: [State; 47 * 2] = [
    state(0x5601, 0, 2, 3),
    state(0x5601, 1, 3, 2),
    state(0x3401, 0, 4, 12),
    state(0x3401, 1, 5, 13),
    state(0x1801, 0, 6, 18),
    state(0x1801, 1, 7, 19),
    state(0x0ac1, 0, 8, 24),
    state(0x0ac1, 1, 9, 25),
    state(0x0521, 0, 10, 58),
    state(0x0521, 1, 11, 59),
    state(0x0221, 0, 76, 66),
    state(0x0221, 1, 77, 67),
    state(0x5601, 0, 14, 13),
    state(0x5601, 1, 15, 12),
    state(0x5401, 0, 16, 28),
    state(0x5401, 1, 17, 29),
    state(0x4801, 0, 18, 28),
    state(0x4801, 1, 19, 29),
    state(0x3801, 0, 20, 28),
    state(0x3801, 1, 21, 29),
    state(0x3001, 0, 22, 34),
    state(0x3001, 1, 23, 35),
    state(0x2401, 0, 24, 36),
    state(0x2401, 1, 25, 37),
    state(0x1c01, 0, 26, 40),
    state(0x1c01, 1, 27, 41),
    state(0x1601, 0, 58, 42),
    state(0x1601, 1, 59, 43),
    state(0x5601, 0, 30, 29),
    state(0x5601, 1, 31, 28),
    state(0x5401, 0, 32, 28),
    state(0x5401, 1, 33, 29),
    state(0x5101, 0, 34, 30),
    state(0x5101, 1, 35, 31),
    state(0x4801, 0, 36, 32),
    state(0x4801, 1, 37, 33),
    state(0x3801, 0, 38, 34),
    state(0x3801, 1, 39, 35),
    state(0x3401, 0, 40, 36),
    state(0x3401, 1, 41, 37),
    state(0x3001, 0, 42, 38),
    state(0x3001, 1, 43, 39),
    state(0x2801, 0, 44, 38),
    state(0x2801, 1, 45, 39),
    state(0x2401, 0, 46, 40),
    state(0x2401, 1, 47, 41),
    state(0x2201, 0, 48, 42),
    state(0x2201, 1, 49, 43),
    state(0x1c01, 0, 50, 44),
    state(0x1c01, 1, 51, 45),
    state(0x1801, 0, 52, 46),
    state(0x1801, 1, 53, 47),
    state(0x1601, 0, 54, 48),
    state(0x1601, 1, 55, 49),
    state(0x1401, 0, 56, 50),
    state(0x1401, 1, 57, 51),
    state(0x1201, 0, 58, 52),
    state(0x1201, 1, 59, 53),
    state(0x1101, 0, 60, 54),
    state(0x1101, 1, 61, 55),
    state(0x0ac1, 0, 62, 56),
    state(0x0ac1, 1, 63, 57),
    state(0x09c1, 0, 64, 58),
    state(0x09c1, 1, 65, 59),
    state(0x08a1, 0, 66, 60),
    state(0x08a1, 1, 67, 61),
    state(0x0521, 0, 68, 62),
    state(0x0521, 1, 69, 63),
    state(0x0441, 0, 70, 64),
    state(0x0441, 1, 71, 65),
    state(0x02a1, 0, 72, 66),
    state(0x02a1, 1, 73, 67),
    state(0x0221, 0, 74, 68),
    state(0x0221, 1, 75, 69),
    state(0x0141, 0, 76, 70),
    state(0x0141, 1, 77, 71),
    state(0x0111, 0, 78, 72),
    state(0x0111, 1, 79, 73),
    state(0x0085, 0, 80, 74),
    state(0x0085, 1, 81, 75),
    state(0x0049, 0, 82, 76),
    state(0x0049, 1, 83, 77),
    state(0x0025, 0, 84, 78),
    state(0x0025, 1, 85, 79),
    state(0x0015, 0, 86, 80),
    state(0x0015, 1, 87, 81),
    state(0x0009, 0, 88, 82),
    state(0x0009, 1, 89, 83),
    state(0x0005, 0, 90, 84),
    state(0x0005, 1, 91, 85),
    state(0x0001, 0, 90, 86),
    state(0x0001, 1, 91, 87),
    state(0x5601, 0, 92, 92),
    state(0x5601, 1, 93, 93),
];

/// `opj_mqc_t`: the decoder of one codeword segment after another.
///
/// The C code writes a marker 0xFF 0xFF behind the segment while it decodes. Here a byte
/// outside the segment reads as 0xFF.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mqc<'a> {
    data: &'a [u8],
    /// The byte the decoder is at.
    bp: usize,
    /// The code register.
    c: u32,
    /// The interval register.
    a: u32,
    /// The number of bits left before the next byte.
    ct: u32,
    /// The state of each context.
    ctxs: [u8; NUM_CONTEXTS],
}

impl<'a> Mqc<'a> {
    pub(crate) fn new() -> Mqc<'a> {
        Mqc {
            data: &[],
            bp: 0,
            c: 0,
            a: 0,
            ct: 0,
            ctxs: [0; NUM_CONTEXTS],
        }
    }

    /// `opj_mqc_resetstates` with the `opj_mqc_setstate` calls that always follow it: the
    /// initial states of ISO 15444-1 table D.7.
    pub(crate) fn reset_states(&mut self) {
        self.ctxs = [0; NUM_CONTEXTS];
        self.ctxs[crate::t1::CTXNO_UNI] = 46 * 2;
        self.ctxs[crate::t1::CTXNO_AGG] = 3 * 2;
        self.ctxs[crate::t1::CTXNO_ZC] = 4 * 2;
    }

    /// `opj_mqc_init_dec`: starts to decode a segment (ISO 15444-1 C.3.5).
    pub(crate) fn init_dec(&mut self, segment: &'a [u8]) {
        self.data = segment;
        self.bp = 0;
        self.c = self.byte(0) << 16;
        self.bytein();
        self.c <<= 7;
        self.ct -= 7;
        self.a = 0x8000;
    }

    /// `opj_mqc_raw_init_dec`: starts to read a segment of raw bits.
    pub(crate) fn raw_init_dec(&mut self, segment: &'a [u8]) {
        self.data = segment;
        self.bp = 0;
        self.c = 0;
        self.ct = 0;
    }

    #[inline(always)]
    fn byte(&self, at: usize) -> u32 {
        match self.data.get(at) {
            Some(&byte) => u32::from(byte),
            None => 0xff,
        }
    }

    /// `opj_mqc_bytein`: the next byte into the code register. Stays before a marker.
    #[inline(always)]
    fn bytein(&mut self) {
        let next = self.byte(self.bp + 1);
        // The additions carry within 32 bits, as in the C code.
        if self.byte(self.bp) == 0xff {
            if next > 0x8f {
                self.c = self.c.wrapping_add(0xff00);
                self.ct = 8;
            } else {
                self.bp += 1;
                self.c = self.c.wrapping_add(next << 9);
                self.ct = 7;
            }
        } else {
            self.bp += 1;
            self.c = self.c.wrapping_add(next << 8);
            self.ct = 8;
        }
    }

    /// `opj_mqc_renormd`.
    #[inline(always)]
    fn renormd(&mut self) {
        loop {
            if self.ct == 0 {
                self.bytein();
            }
            self.a <<= 1;
            self.c <<= 1;
            self.ct -= 1;
            if self.a >= 0x8000 {
                break;
            }
        }
    }

    /// `opj_mqc_decode`: decodes a symbol in a context (ISO 15444-1 C.3.2).
    #[inline(always)]
    pub(crate) fn decode(&mut self, ctxno: usize) -> u32 {
        let state = &MQC_STATES[usize::from(self.ctxs[ctxno])];
        self.a = self.a.wrapping_sub(state.qeval);
        if (self.c >> 16) < state.qeval {
            // opj_mqc_lpsexchange
            let symbol = if self.a < state.qeval {
                self.ctxs[ctxno] = state.nmps;
                state.mps
            } else {
                self.ctxs[ctxno] = state.nlps;
                state.mps ^ 1
            };
            self.a = state.qeval;
            self.renormd();
            u32::from(symbol)
        } else {
            self.c -= state.qeval << 16;
            if (self.a & 0x8000) != 0 {
                return u32::from(state.mps);
            }
            // opj_mqc_mpsexchange
            let symbol = if self.a < state.qeval {
                self.ctxs[ctxno] = state.nlps;
                state.mps ^ 1
            } else {
                self.ctxs[ctxno] = state.nmps;
                state.mps
            };
            self.renormd();
            u32::from(symbol)
        }
    }

    /// `opj_mqc_raw_decode`: reads one bit of a raw segment.
    #[inline(always)]
    pub(crate) fn raw_decode(&mut self) -> u32 {
        if self.ct == 0 {
            let byte = self.byte(self.bp);
            if self.c == 0xff {
                if byte > 0x8f {
                    self.ct = 8;
                } else {
                    self.c = byte;
                    self.bp += 1;
                    self.ct = 7;
                }
            } else {
                self.c = byte;
                self.bp += 1;
                self.ct = 8;
            }
        }
        self.ct -= 1;
        (self.c >> self.ct) & 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_the_sequence_of_the_standard() {
        // The test sequence of ITU-T T.88 annex H.2, which defines the same coder.
        let coded = [
            0x84, 0xC7, 0x3B, 0xFC, 0xE1, 0xA1, 0x43, 0x04, 0x02, 0x20, 0x00, 0x00, 0x41, 0x0D,
            0xBB, 0x86, 0xF4, 0x31, 0x7F, 0xFF, 0x88, 0xFF, 0x37, 0x47, 0x1A, 0xDB, 0x6A, 0xDF,
            0xFF, 0xAC,
        ];
        let expected = [
            0x00, 0x02, 0x00, 0x51, 0x00, 0x00, 0x00, 0xC0, 0x03, 0x52, 0x87, 0x2A, 0xAA, 0xAA,
            0xAA, 0xAA, 0x82, 0xC0, 0x20, 0x00, 0xFC, 0xD7, 0x9E, 0xF6, 0xBF, 0x7F, 0xED, 0x90,
            0x4F, 0x46, 0xA3, 0xBF,
        ];
        let mut mqc = Mqc::new();
        mqc.init_dec(&coded);
        for byte in expected {
            let decoded = (0..8).fold(0, |value, _| (value << 1) | mqc.decode(0));
            assert_eq!(decoded, byte);
        }
    }
}
