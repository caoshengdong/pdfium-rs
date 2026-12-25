// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/cfx_bitstream.cpp, cfx_bitstream.h

//! Reading bits from bytes, most significant bit first.

/// `CFX_BitStream`: reads groups of up to 32 bits from a byte slice.
#[derive(Debug, Clone)]
pub struct BitStream<'a> {
    bit_pos: usize,
    bit_size: usize,
    data: &'a [u8],
}

impl<'a> BitStream<'a> {
    /// `CFX_BitStream(pdfium::span<const uint8_t> pData)`
    pub fn new(data: &'a [u8]) -> Self {
        // PDFium checks that the size in bits does not overflow. A slice is
        // never that long.
        BitStream {
            bit_pos: 0,
            bit_size: data.len().saturating_mul(8),
            data,
        }
    }

    /// `ByteAlign`: moves to the next byte boundary, if not at one.
    pub fn byte_align(&mut self) {
        // `FxAlignToBoundary<8>`
        self.bit_pos = self.bit_pos.wrapping_add(7) & !7;
    }

    /// `IsEOF`
    #[inline]
    pub fn is_eof(&self) -> bool {
        self.bit_pos >= self.bit_size
    }

    /// `GetPos`: the position in bits. It can be past the end.
    #[inline]
    pub fn get_pos(&self) -> usize {
        self.bit_pos
    }

    /// `GetBits`: the next `n_bits` bits (1 to 32) as a number, the first
    /// bit read being the most significant. When fewer bits are left, the
    /// result is 0 and the position does not move.
    pub fn get_bits(&mut self, n_bits: u32) -> u32 {
        // PDFium asserts this in debug builds only; outside the range its
        // shifts are undefined.
        if n_bits == 0 || n_bits > 32 {
            return 0;
        }
        let n = n_bits as usize;
        if n > self.bit_size || self.bit_pos > self.bit_size - n {
            return 0;
        }
        // The check above keeps every byte read below inside the data.
        let byte_at = |pos: usize| self.data.get(pos).copied().unwrap_or(0) as u32;

        let bit_pos = (self.bit_pos % 8) as u32;
        let mut byte_pos = self.bit_pos / 8;
        let current_byte = byte_at(byte_pos);

        if n_bits == 1 {
            let bit = u32::from(current_byte & (1 << (7 - bit_pos)) != 0);
            self.bit_pos += 1;
            return bit;
        }

        let mut bit_left = n_bits;
        let mut result: u32 = 0;

        if bit_pos != 0 {
            let bits_readable = 8 - bit_pos;
            if bits_readable >= bit_left {
                result = (current_byte & (0xff >> bit_pos)) >> (bits_readable - bit_left);
                self.bit_pos += bit_left as usize;
                return result;
            }
            bit_left -= bits_readable;
            result = (current_byte & ((1 << bits_readable) - 1)) << bit_left;
            byte_pos += 1;
        }

        while bit_left >= 8 {
            bit_left -= 8;
            result |= byte_at(byte_pos) << bit_left;
            byte_pos += 1;
        }

        if bit_left != 0 {
            result |= byte_at(byte_pos) >> (8 - bit_left);
        }

        self.bit_pos += n;
        result
    }

    /// `SkipBits`: moves forward, also past the end.
    #[inline]
    pub fn skip_bits(&mut self, n_bits: usize) {
        // Wraps, as `size_t` does.
        self.bit_pos = self.bit_pos.wrapping_add(n_bits);
    }

    /// `Rewind`
    #[inline]
    pub fn rewind(&mut self) {
        self.bit_pos = 0;
    }

    /// `BitsRemaining`
    #[inline]
    pub fn bits_remaining(&self) -> usize {
        self.bit_size.saturating_sub(self.bit_pos)
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/cfx_bitstream_unittest.cpp

    use super::*;

    fn reference_get_bits32(data: &[u8], bitpos: usize, nbits: u32) -> u32 {
        let mut result: u32 = 0;
        for i in 0..nbits as usize {
            if data[(bitpos + i) / 8] & (1 << (7 - (bitpos + i) % 8)) != 0 {
                result |= 1 << (nbits as usize - i - 1);
            }
        }
        result
    }

    #[test]
    fn fxcrt_bit_stream() {
        const DATA: [u8; 8] = [0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77];
        let mut bitstream = BitStream::new(&DATA);

        // Initial state.
        assert!(!bitstream.is_eof());
        assert_eq!(0, bitstream.get_pos());
        assert_eq!(64, bitstream.bits_remaining());

        // Read, read, read!
        assert_eq!(0x00, bitstream.get_bits(8));
        assert_eq!(8, bitstream.get_pos());
        assert_eq!(56, bitstream.bits_remaining());

        assert_eq!(0x00, bitstream.get_bits(1));
        assert_eq!(9, bitstream.get_pos());
        assert_eq!(55, bitstream.bits_remaining());

        assert_eq!(0x00, bitstream.get_bits(2));
        assert_eq!(11, bitstream.get_pos());
        assert_eq!(53, bitstream.bits_remaining());

        assert_eq!(0x04, bitstream.get_bits(3));
        assert_eq!(14, bitstream.get_pos());
        assert_eq!(50, bitstream.bits_remaining());

        assert_eq!(0x04, bitstream.get_bits(4));
        assert_eq!(18, bitstream.get_pos());
        assert_eq!(46, bitstream.bits_remaining());

        assert_eq!(0x44, bitstream.get_bits(7));
        assert_eq!(25, bitstream.get_pos());
        assert_eq!(39, bitstream.bits_remaining());

        assert_eq!(0xCD, bitstream.get_bits(9));
        assert_eq!(34, bitstream.get_pos());
        assert_eq!(30, bitstream.bits_remaining());

        assert_eq!(0x08AA, bitstream.get_bits(15));
        assert_eq!(49, bitstream.get_pos());
        assert_eq!(15, bitstream.bits_remaining());

        // Cannot advance past the end.
        assert_eq!(0x00, bitstream.get_bits(16));
        assert_eq!(49, bitstream.get_pos());
        assert_eq!(15, bitstream.bits_remaining());

        // Make sure SkipBits() works.
        bitstream.skip_bits(14);
        assert_eq!(63, bitstream.get_pos());
        assert_eq!(1, bitstream.bits_remaining());

        bitstream.skip_bits(2);
        assert_eq!(65, bitstream.get_pos());
        assert_eq!(0, bitstream.bits_remaining());
        assert!(bitstream.is_eof());

        // Make sure Rewind() works.
        bitstream.rewind();
        assert!(!bitstream.is_eof());
        assert_eq!(0, bitstream.get_pos());
        assert_eq!(64, bitstream.bits_remaining());

        // Read some more.
        bitstream.skip_bits(5);
        assert_eq!(5, bitstream.get_pos());
        assert_eq!(59, bitstream.bits_remaining());

        assert_eq!(0x0448, bitstream.get_bits(17));
        assert_eq!(22, bitstream.get_pos());
        assert_eq!(42, bitstream.bits_remaining());

        // Make sure ByteAlign() works.
        bitstream.byte_align();
        assert_eq!(24, bitstream.get_pos());
        assert_eq!(40, bitstream.bits_remaining());

        assert_eq!(0x19A22AB3, bitstream.get_bits(31));
        assert_eq!(55, bitstream.get_pos());
        assert_eq!(9, bitstream.bits_remaining());

        // Do some bigger reads.
        bitstream.rewind();
        assert_eq!(0x112233, bitstream.get_bits(32));
        assert_eq!(32, bitstream.get_pos());
        assert_eq!(32, bitstream.bits_remaining());

        bitstream.rewind();
        bitstream.skip_bits(31);
        assert_eq!(0xA22AB33B, bitstream.get_bits(32));
        assert_eq!(63, bitstream.get_pos());
        assert_eq!(1, bitstream.bits_remaining());

        // Skip past the end.
        bitstream.skip_bits(1000);
        assert!(bitstream.is_eof());
        assert_eq!(1063, bitstream.get_pos());
        assert_eq!(0, bitstream.bits_remaining());
        assert_eq!(0, bitstream.get_bits(4));

        // Align past the end.
        bitstream.byte_align();
        assert!(bitstream.is_eof());
        assert_eq!(1064, bitstream.get_pos());
        assert_eq!(0, bitstream.bits_remaining());
        assert_eq!(0, bitstream.get_bits(4));
    }

    #[test]
    fn fxcrt_bit_stream_empty() {
        let mut bitstream = BitStream::new(&[]);
        assert!(bitstream.is_eof());
        assert_eq!(0, bitstream.get_pos());
        assert_eq!(0, bitstream.bits_remaining());

        // Getting bits returns zero and doesn't advance.
        assert_eq!(0, bitstream.get_bits(4));
        assert_eq!(0, bitstream.get_pos());

        // Skip past the end.
        bitstream.skip_bits(63);
        assert!(bitstream.is_eof());
        assert_eq!(63, bitstream.get_pos());
        assert_eq!(0, bitstream.bits_remaining());
        assert_eq!(0, bitstream.get_bits(4));

        // Align past the end.
        bitstream.byte_align();
        assert!(bitstream.is_eof());
        assert_eq!(64, bitstream.get_pos());
        assert_eq!(0, bitstream.bits_remaining());
        assert_eq!(0, bitstream.get_bits(4));
    }

    #[test]
    fn fxcrt_bit_stream_big() {
        // We can't actually allocate enough memory to test the limits of
        // the bitstream arithmetic, but as long as we don't try to extract
        // any bits, the calculations should be unaffected.
        //
        // The original makes a span that claims to be this long. Here the
        // size is set directly instead.
        const NOT_REALLY_BIG_ENOUGH: [u8; 32] = [0; 32];
        const ALLOCATION_BYTES: usize = usize::MAX / 8;
        const ALLOCATION_BITS: usize = ALLOCATION_BYTES * 8;
        let mut bitstream = BitStream::new(&NOT_REALLY_BIG_ENOUGH);
        bitstream.bit_size = ALLOCATION_BITS;
        assert!(!bitstream.is_eof());
        assert_eq!(0, bitstream.get_pos());
        assert_eq!(ALLOCATION_BITS, bitstream.bits_remaining());

        // Skip some bits.
        bitstream.skip_bits(ALLOCATION_BITS - 1023);
        assert!(!bitstream.is_eof());
        assert_eq!(ALLOCATION_BITS - 1023, bitstream.get_pos());
        assert_eq!(1023, bitstream.bits_remaining());

        // Align to byte.
        bitstream.byte_align();
        assert!(!bitstream.is_eof());
        assert_eq!(ALLOCATION_BITS - 1016, bitstream.get_pos());
        assert_eq!(1016, bitstream.bits_remaining());
    }

    #[test]
    fn fxcrt_bit_stream_same_as_reference_get_bits32() {
        const DATA: [u8; 8] = [0xDE, 0x3F, 0xB1, 0x7C, 0x12, 0x9A, 0x04, 0x56];
        let mut bitstream = BitStream::new(&DATA);
        for nbits in 1..=32u32 {
            for bitpos in 0..DATA.len() * 8 - nbits as usize {
                bitstream.rewind();
                bitstream.skip_bits(bitpos);
                assert_eq!(
                    bitstream.get_bits(nbits),
                    reference_get_bits32(&DATA, bitpos, nbits),
                    "{nbits} bits at {bitpos}"
                );
            }
        }
    }

    // Not in PDFium: counts that its debug assertions exclude.
    #[test]
    fn get_bits_out_of_range_count() {
        let mut bitstream = BitStream::new(&[0xff; 8]);
        assert_eq!(0, bitstream.get_bits(0));
        assert_eq!(0, bitstream.get_bits(33));
        assert_eq!(0, bitstream.get_pos());
        // The last bits of the data.
        bitstream.skip_bits(61);
        assert_eq!(7, bitstream.get_bits(3));
        assert!(bitstream.is_eof());
    }
}
