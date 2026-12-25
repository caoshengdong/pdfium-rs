// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_huffman_decoder.cpp,
// jbig2_huffman_decoder.h

use crate::bit_stream::BitStream;
use crate::huffman_table::HuffmanTable;

/// What `CJBig2_HuffmanDecoder::DecodeAValue` returns: 0 with a value, -1
/// for an error, or `kJBig2OOB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HuffmanValue {
    Value(i32),
    Oob,
    Error,
}

impl HuffmanValue {
    /// The value, if the decoder returned 0.
    pub fn value(self) -> Option<i32> {
        match self {
            HuffmanValue::Value(value) => Some(value),
            _ => None,
        }
    }
}

/// `CJBig2_HuffmanDecoder`: reads values coded with a Huffman table from a
/// stream. It has no state of its own, so it is made where it is used and
/// gives the stream back at once.
pub struct HuffmanDecoder<'s, 'a> {
    stream: &'s mut BitStream<'a>,
}

impl<'s, 'a> HuffmanDecoder<'s, 'a> {
    pub fn new(stream: &'s mut BitStream<'a>) -> Self {
        Self { stream }
    }

    /// `DecodeAValue`
    pub fn decode_a_value(&mut self, table: &HuffmanTable) -> HuffmanValue {
        // FX_SAFE_UINT32
        let mut safe_val: u32 = 0;
        let max_codelen = table.max_code_len();
        for bits in 1..=max_codelen {
            let Some(tmp) = self.stream.read_1_bit() else {
                return HuffmanValue::Error;
            };

            // `<<= 1` is valid for as long as no bit is lost.
            let Some(shifted) = safe_val.checked_mul(2) else {
                return HuffmanValue::Error;
            };
            safe_val = shifted | tmp;

            let Some(line) = table.find_line(bits, safe_val) else {
                continue;
            };

            let i = line as usize;
            // Wrapping as the `uint32_t` arithmetic on the size does in C++.
            if table.is_htoob() && line == table.size().wrapping_sub(1) {
                return HuffmanValue::Oob;
            }

            let (Some(&rangelen), Some(&rangelow)) =
                (table.get_rangelen().get(i), table.get_rangelow().get(i))
            else {
                return HuffmanValue::Error;
            };
            let Some(tmp) = self.stream.read_n_bits(rangelen as u32) else {
                return HuffmanValue::Error;
            };

            let offset: u32 = if table.is_htoob() { 3 } else { 2 };
            // `int` and `uint32_t` mix as unsigned in C++, so these wrap.
            let result = if line == table.size().wrapping_sub(offset) {
                (rangelow as u32).wrapping_sub(tmp)
            } else {
                (rangelow as u32).wrapping_add(tmp)
            };
            return HuffmanValue::Value(result as i32);
        }
        HuffmanValue::Error
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;

    fn decode_all(table: &HuffmanTable, data: &[u8], count: usize) -> Vec<HuffmanValue> {
        let mut stream = BitStream::new(data, 0);
        (0..count)
            .map(|_| HuffmanDecoder::new(&mut stream).decode_a_value(table))
            .collect()
    }

    #[test]
    fn standard_table_1() {
        let table = HuffmanTable::new_standard(1);
        // 0 0101 | 10 00000011 | 110 0000000000000001 | 111 + 32 bits of 2.
        // = 5, 16 + 3, 272 + 1, 65808 + 2.
        let data = [
            0b0010_1100,
            0b0000_0111,
            0b1000_0000,
            0b0000_0000,
            0b0111_1000,
            0,
            0,
            0,
            0b0001_0000,
        ];
        // Three zero bits are left: a code of one bit and a range that is
        // read short, as `readNBits` allows. After that the stream is empty.
        assert_eq!(
            decode_all(&table, &data, 6),
            [
                HuffmanValue::Value(5),
                HuffmanValue::Value(19),
                HuffmanValue::Value(273),
                HuffmanValue::Value(65810),
                HuffmanValue::Value(0),
                HuffmanValue::Error,
            ]
        );
    }

    #[test]
    fn standard_table_2_oob_and_lower_range() {
        // Table B.2: 0 -> 0, 10 -> 1, 110 -> 2, 1110 + 3 bits -> 3..10,
        // 11110 + 6 bits -> 11..74, 111110 + 32 bits -> 75.., 111111 -> OOB.
        let table = HuffmanTable::new_standard(2);
        let data = [0b0101_1011, 0b1010_1111, 0b1110_0000];
        assert_eq!(
            decode_all(&table, &data, 5),
            [
                HuffmanValue::Value(0),
                HuffmanValue::Value(1),
                HuffmanValue::Value(2),
                HuffmanValue::Value(3 + 5),
                HuffmanValue::Oob,
            ]
        );

        // Table B.3 has a lower range: 11111111 + 32 bits -> -257 - n.
        let table = HuffmanTable::new_standard(3);
        let data = [0xff, 0, 0, 0, 3, 0b1111_1110, 0, 0, 0, 0];
        assert_eq!(
            decode_all(&table, &data, 2),
            [HuffmanValue::Value(-260), HuffmanValue::Value(-256)]
        );
    }

    #[test]
    fn every_standard_code_decodes_to_its_line() {
        for idx in 1..HuffmanTable::NUM_HUFFMAN_TABLES {
            let table = HuffmanTable::new_standard(idx);
            for (i, code) in table.get_codes().iter().enumerate() {
                if code.codelen == 0 {
                    continue;
                }
                // The code, left-aligned, followed by zeros for the range.
                let mut data = [0u8; 12];
                let bits = (u64::from(code.code)) << (64 - code.codelen);
                data[..8].copy_from_slice(&bits.to_be_bytes());
                let mut stream = BitStream::new(&data, 0);
                let value = HuffmanDecoder::new(&mut stream).decode_a_value(&table);
                let size = table.size() as usize;
                if table.is_htoob() && i == size - 1 {
                    assert_eq!(value, HuffmanValue::Oob, "table {idx} line {i}");
                } else {
                    assert_eq!(
                        value,
                        HuffmanValue::Value(table.get_rangelow()[i]),
                        "table {idx} line {i}"
                    );
                    assert_eq!(
                        stream.get_bit_pos(),
                        code.codelen + table.get_rangelen()[i] as u32,
                        "table {idx} line {i}"
                    );
                }
            }
        }
    }

    #[test]
    fn empty_stream_and_empty_table() {
        let table = HuffmanTable::new_standard(1);
        assert_eq!(decode_all(&table, &[], 1), [HuffmanValue::Error]);
        let empty = HuffmanTable::new_from_prefix_lengths(&[]);
        assert_eq!(decode_all(&empty, &[0xff], 1), [HuffmanValue::Error]);
    }
}
