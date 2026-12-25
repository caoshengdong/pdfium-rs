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
// Ported from PDFium: third_party/libopenjpeg/src/bio.c

//! Reading single bits from the packet headers.

/// `opj_bio_t`: the bit reader. A byte that follows 0xFF carries seven bits.
#[derive(Debug)]
pub(crate) struct Bio<'a> {
    data: &'a [u8],
    pos: usize,
    /// Two bytes: the last one read, and the one before it.
    buf: u32,
    /// The number of bits left in the low byte of `buf`.
    ct: u32,
}

impl<'a> Bio<'a> {
    /// `opj_bio_init_dec`.
    pub(crate) fn new(data: &'a [u8]) -> Bio<'a> {
        Bio {
            data,
            pos: 0,
            buf: 0,
            ct: 0,
        }
    }

    /// `opj_bio_numbytes`: the number of bytes read.
    pub(crate) fn numbytes(&self) -> usize {
        self.pos
    }

    /// `opj_bio_bytein`: false at the end of the data, which then reads as zero bits.
    fn bytein(&mut self) -> bool {
        self.buf = (self.buf << 8) & 0xffff;
        self.ct = if self.buf == 0xff00 { 7 } else { 8 };
        let Some(&byte) = self.data.get(self.pos) else {
            return false;
        };
        self.pos += 1;
        self.buf |= u32::from(byte);
        true
    }

    /// `opj_bio_getbit`.
    fn getbit(&mut self) -> u32 {
        if self.ct == 0 {
            self.bytein();
        }
        self.ct -= 1;
        (self.buf >> self.ct) & 1
    }

    /// `opj_bio_read`: `n` bits, the most significant one first. Of more than 32 bits only
    /// the last 32 are kept.
    pub(crate) fn read(&mut self, n: u32) -> u32 {
        (0..n).fold(0, |value, _| (value << 1) | self.getbit())
    }

    /// `opj_bio_inalign`: skips to the next byte; false when a stuffed byte is missing.
    pub(crate) fn inalign(&mut self) -> bool {
        if (self.buf & 0xff) == 0xff && !self.bytein() {
            return false;
        }
        self.ct = 0;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_seven_bits_after_ff() {
        let mut bio = Bio::new(&[0xff, 0x7f, 0x80]);
        assert_eq!(bio.read(8), 0xff);
        assert_eq!(bio.read(7), 0x7f);
        assert_eq!(bio.read(1), 1);
        assert!(bio.inalign());
        assert_eq!(bio.numbytes(), 3);
        assert_eq!(bio.read(9), 0);
    }

    #[test]
    fn inalign_needs_the_stuffed_byte() {
        let mut bio = Bio::new(&[0xff]);
        assert_eq!(bio.read(8), 0xff);
        assert!(!bio.inalign());
    }
}
