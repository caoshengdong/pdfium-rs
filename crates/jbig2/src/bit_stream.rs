// Copyright 2015 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_bit_stream.cpp,
// jbig2_bit_stream.h

/// `ValidatedSpan`: a stream of more than 256 MiB is treated as empty.
fn validated_span(sp: &[u8]) -> &[u8] {
    if sp.len() > 256 * 1024 * 1024 {
        return &[];
    }
    sp
}

/// `CJBig2_BitStream`: the reader over a JBIG2 stream, bit by bit or byte by
/// byte. `key` identifies the stream in the symbol dictionary cache.
///
/// The `read` methods return `None` where the C++ ones return -1.
pub struct BitStream<'a> {
    span: &'a [u8],
    /// Stays at or below `span.len()`, except after `set_bit_pos`.
    byte_idx: u32,
    /// Always in `0..=7`.
    bit_idx: u32,
    key: u64,
}

impl<'a> BitStream<'a> {
    pub fn new(src_stream: &'a [u8], key: u64) -> Self {
        Self {
            span: validated_span(src_stream),
            byte_idx: 0,
            bit_idx: 0,
            key,
        }
    }

    fn cur_bit(&self) -> u32 {
        // Callers have checked `is_in_bounds()`.
        let byte = self.span.get(self.byte_idx as usize).copied().unwrap_or(0);
        u32::from((byte >> (7 - self.bit_idx)) & 0x01)
    }

    /// `readNBits`, both the `uint32_t` and the `int32_t` form: the latter is
    /// this value reinterpreted. When fewer than `bits` bits are left, the
    /// ones that are there are returned; of more than 32 bits the first ones
    /// are shifted out and lost.
    pub fn read_n_bits(&mut self, bits: u32) -> Option<u32> {
        if !self.is_in_bounds() {
            return None;
        }
        let mut bit_pos = self.get_bit_pos();
        if bit_pos > self.length_in_bits() {
            return None;
        }
        let mut result: u32 = 0;
        // Wrapping as the `uint32_t` sum does in C++.
        if bit_pos.wrapping_add(bits) <= self.length_in_bits() {
            bit_pos = bits;
        } else {
            bit_pos = self.length_in_bits() - bit_pos;
        }
        while bit_pos > 0 {
            result = (result << 1) | self.cur_bit();
            self.advance_bit();
            bit_pos -= 1;
        }
        Some(result)
    }

    /// `read1Bit`
    pub fn read_1_bit(&mut self) -> Option<u32> {
        if !self.is_in_bounds() {
            return None;
        }
        let result = self.cur_bit();
        self.advance_bit();
        Some(result)
    }

    /// `read1Byte`
    pub fn read_1_byte(&mut self) -> Option<u8> {
        let result = *self.span.get(self.byte_idx as usize)?;
        self.byte_idx += 1;
        Some(result)
    }

    /// `readInteger`: four bytes, most significant first.
    pub fn read_integer(&mut self) -> Option<u32> {
        let start = self.byte_idx as usize;
        let bytes = self.span.get(start..start.checked_add(4)?)?;
        let result = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        self.byte_idx += 4;
        Some(result)
    }

    /// `readShortInteger`: two bytes, most significant first.
    pub fn read_short_integer(&mut self) -> Option<u16> {
        let start = self.byte_idx as usize;
        let bytes = self.span.get(start..start.checked_add(2)?)?;
        let result = u16::from_be_bytes([bytes[0], bytes[1]]);
        self.byte_idx += 2;
        Some(result)
    }

    /// `alignByte`
    pub fn align_byte(&mut self) {
        if self.bit_idx != 0 {
            self.add_offset(1);
            self.bit_idx = 0;
        }
    }

    /// `getCurByte`
    pub fn get_cur_byte(&self) -> u8 {
        self.span.get(self.byte_idx as usize).copied().unwrap_or(0)
    }

    /// `incByteIdx`
    pub fn inc_byte_idx(&mut self) {
        self.add_offset(1);
    }

    /// `getCurByte_arith`
    pub fn get_cur_byte_arith(&self) -> u8 {
        self.span
            .get(self.byte_idx as usize)
            .copied()
            .unwrap_or(0xff)
    }

    /// `getNextByte_arith`
    pub fn get_next_byte_arith(&self) -> u8 {
        self.span
            .get(self.byte_idx as usize + 1)
            .copied()
            .unwrap_or(0xff)
    }

    /// `getOffset`
    pub fn get_offset(&self) -> u32 {
        self.byte_idx
    }

    /// `setOffset`
    pub fn set_offset(&mut self, offset: u32) {
        // The length is at most 256 MiB, so it fits.
        self.byte_idx = offset.min(self.span.len() as u32);
    }

    /// `addOffset`
    pub fn add_offset(&mut self, delta: u32) {
        if let Some(new_offset) = self.byte_idx.checked_add(delta) {
            self.set_offset(new_offset);
        }
    }

    /// `getBitPos`
    pub fn get_bit_pos(&self) -> u32 {
        // Wrapping as in C++; `set_bit_pos` can leave any byte index behind.
        (self.byte_idx << 3).wrapping_add(self.bit_idx)
    }

    /// `setBitPos`
    pub fn set_bit_pos(&mut self, bit_pos: u32) {
        self.byte_idx = bit_pos >> 3;
        self.bit_idx = bit_pos & 7;
    }

    /// `getBufSpan`
    pub fn get_buf_span(&self) -> &'a [u8] {
        self.span
    }

    /// `getCurrentSpan`: the next `size` bytes, or `None` if there are not
    /// that many (where the C++ span check would stop the program).
    pub fn get_current_span(&self, size: u32) -> Option<&'a [u8]> {
        let start = self.byte_idx as usize;
        self.span.get(start..start.checked_add(size as usize)?)
    }

    /// `getByteLeft`. A byte index past the end, which only `set_bit_pos` can
    /// produce and which is fatal in C++, counts as nothing left.
    pub fn get_byte_left(&self) -> u32 {
        (self.span.len() as u32).saturating_sub(self.byte_idx)
    }

    /// `getKey`
    pub fn get_key(&self) -> u64 {
        self.key
    }

    /// `IsInBounds`
    pub fn is_in_bounds(&self) -> bool {
        (self.byte_idx as usize) < self.span.len()
    }

    fn advance_bit(&mut self) {
        if self.bit_idx == 7 {
            self.byte_idx += 1;
            self.bit_idx = 0;
        } else {
            self.bit_idx += 1;
        }
    }

    fn length_in_bits(&self) -> u32 {
        // At most 256 MiB * 8 = 1 << 31.
        (self.span.len() as u32) * 8
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcodec/jbig2/jbig2_bit_stream_unittest.cpp
    use super::*;

    #[test]
    fn read_n_bits() {
        let data = [0xb1u8]; // 10110001
        let mut stream = BitStream::new(&data, 0);

        assert_eq!(stream.read_n_bits(1), Some(1));
        assert_eq!(stream.read_n_bits(1).map(|v| v as i32), Some(0));
        assert_eq!(stream.read_n_bits(2).map(|v| v as i32), Some(3));
        assert_eq!(stream.read_n_bits(4).map(|v| v as i32), Some(1));
    }

    #[test]
    fn read_n_bits_larger_then_data() {
        let data = [0xb1u8]; // 10110001
        let mut stream = BitStream::new(&data, 42);

        assert_eq!(stream.read_n_bits(10), Some(0xb1));
    }

    #[test]
    fn read_n_bits_null_stream() {
        let mut stream = BitStream::new(&[], 0);

        assert_eq!(stream.read_n_bits(1), None);
        assert_eq!(stream.read_n_bits(2), None);
    }

    #[test]
    fn read_n_bits_out_of_bounds() {
        let data = [0xb1u8]; // 10110001
        let mut stream = BitStream::new(&data, 42);

        assert_eq!(stream.read_n_bits(8), Some(0xb1));
        assert_eq!(stream.read_n_bits(2), None);
    }

    #[test]
    fn read_n_bits_where_n_is_36() {
        let data = [0xb0u8, 0x01, 0x00, 0x00, 0x40];
        let mut stream = BitStream::new(&data, 42);

        // This will shift off the top two bits and they end up lost.
        assert_eq!(stream.read_n_bits(34), Some(0xc004_0001));
    }

    // The rest is not in PDFium.

    #[test]
    fn integers_and_offsets() {
        let data = [0x12u8, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde];
        let mut stream = BitStream::new(&data, 7);
        assert_eq!(stream.get_key(), 7);
        assert_eq!(stream.read_integer(), Some(0x1234_5678));
        assert_eq!(stream.get_offset(), 4);
        assert_eq!(stream.read_integer(), None);
        assert_eq!(stream.get_offset(), 4);
        assert_eq!(stream.read_short_integer(), Some(0x9abc));
        assert_eq!(stream.read_short_integer(), None);
        assert_eq!(stream.get_byte_left(), 1);
        assert_eq!(stream.read_1_byte(), Some(0xde));
        assert_eq!(stream.read_1_byte(), None);
        assert_eq!(stream.get_cur_byte(), 0);
        assert_eq!(stream.get_cur_byte_arith(), 0xff);
        assert_eq!(stream.get_next_byte_arith(), 0xff);
        assert!(!stream.is_in_bounds());

        stream.set_offset(100);
        assert_eq!(stream.get_offset(), 7);
        stream.set_offset(1);
        stream.add_offset(u32::MAX);
        assert_eq!(stream.get_offset(), 1);
        assert_eq!(stream.get_current_span(2), Some(&data[1..3]));
        assert_eq!(stream.get_current_span(7), None);

        assert_eq!(stream.read_1_bit(), Some(0));
        assert_eq!(stream.read_1_bit(), Some(0));
        assert_eq!(stream.read_1_bit(), Some(1));
        assert_eq!(stream.get_bit_pos(), 11);
        stream.align_byte();
        assert_eq!(stream.get_bit_pos(), 16);
        stream.align_byte();
        assert_eq!(stream.get_bit_pos(), 16);

        stream.set_bit_pos(1000);
        assert_eq!(stream.get_byte_left(), 0);
        assert_eq!(stream.read_n_bits(1), None);
        assert_eq!(stream.read_1_bit(), None);
    }
}
