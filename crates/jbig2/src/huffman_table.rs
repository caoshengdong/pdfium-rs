// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_huffman_table.cpp,
// jbig2_huffman_table.h

use crate::bit_stream::BitStream;

/// `JBig2HuffmanCode`
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HuffmanCode {
    pub codelen: u32,
    pub code: u32,
}

/// `JBig2TableLine`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableLine {
    pub preflen: u8,
    pub rangelen: u8,
    pub rangelow: i32,
}

const fn line(preflen: u8, rangelen: u8, rangelow: i32) -> TableLine {
    TableLine {
        preflen,
        rangelen,
        rangelow,
    }
}

/// The `HuffmanTable` struct of the C++ file: one of the standard tables of
/// Annex B.5.
///
/// If `htoob` is set, the last line is for the OOB symbol. Its RANGELEN and
/// RANGELOW are ignored. The last two lines (before the OOB symbol line, if
/// present) are for the -infinity...value range and the value...infinity
/// range. If this table has no -infinity...value range, its PREFLEN is 0.
struct StandardTable {
    htoob: bool,
    lines: &'static [TableLine],
}

const TABLE_LINE_1: [TableLine; 5] = [
    line(1, 4, 0),
    line(2, 8, 16),
    line(3, 16, 272),
    line(0, 32, -1),
    line(3, 32, 65808),
];

const TABLE_LINE_2: [TableLine; 8] = [
    line(1, 0, 0),
    line(2, 0, 1),
    line(3, 0, 2),
    line(4, 3, 3),
    line(5, 6, 11),
    line(0, 32, -1),
    line(6, 32, 75),
    line(6, 0, 0),
];

const TABLE_LINE_3: [TableLine; 9] = [
    line(8, 8, -256),
    line(1, 0, 0),
    line(2, 0, 1),
    line(3, 0, 2),
    line(4, 3, 3),
    line(5, 6, 11),
    line(8, 32, -257),
    line(7, 32, 75),
    line(6, 0, 0),
];

const TABLE_LINE_4: [TableLine; 7] = [
    line(1, 0, 1),
    line(2, 0, 2),
    line(3, 0, 3),
    line(4, 3, 4),
    line(5, 6, 12),
    line(0, 32, -1),
    line(5, 32, 76),
];

const TABLE_LINE_5: [TableLine; 8] = [
    line(7, 8, -255),
    line(1, 0, 1),
    line(2, 0, 2),
    line(3, 0, 3),
    line(4, 3, 4),
    line(5, 6, 12),
    line(7, 32, -256),
    line(6, 32, 76),
];

const TABLE_LINE_6: [TableLine; 14] = [
    line(5, 10, -2048),
    line(4, 9, -1024),
    line(4, 8, -512),
    line(4, 7, -256),
    line(5, 6, -128),
    line(5, 5, -64),
    line(4, 5, -32),
    line(2, 7, 0),
    line(3, 7, 128),
    line(3, 8, 256),
    line(4, 9, 512),
    line(4, 10, 1024),
    line(6, 32, -2049),
    line(6, 32, 2048),
];

const TABLE_LINE_7: [TableLine; 15] = [
    line(4, 9, -1024),
    line(3, 8, -512),
    line(4, 7, -256),
    line(5, 6, -128),
    line(5, 5, -64),
    line(4, 5, -32),
    line(4, 5, 0),
    line(5, 5, 32),
    line(5, 6, 64),
    line(4, 7, 128),
    line(3, 8, 256),
    line(3, 9, 512),
    line(3, 10, 1024),
    line(5, 32, -1025),
    line(5, 32, 2048),
];

const TABLE_LINE_8: [TableLine; 21] = [
    line(8, 3, -15),
    line(9, 1, -7),
    line(8, 1, -5),
    line(9, 0, -3),
    line(7, 0, -2),
    line(4, 0, -1),
    line(2, 1, 0),
    line(5, 0, 2),
    line(6, 0, 3),
    line(3, 4, 4),
    line(6, 1, 20),
    line(4, 4, 22),
    line(4, 5, 38),
    line(5, 6, 70),
    line(5, 7, 134),
    line(6, 7, 262),
    line(7, 8, 390),
    line(6, 10, 646),
    line(9, 32, -16),
    line(9, 32, 1670),
    line(2, 0, 0),
];

const TABLE_LINE_9: [TableLine; 22] = [
    line(8, 4, -31),
    line(9, 2, -15),
    line(8, 2, -11),
    line(9, 1, -7),
    line(7, 1, -5),
    line(4, 1, -3),
    line(3, 1, -1),
    line(3, 1, 1),
    line(5, 1, 3),
    line(6, 1, 5),
    line(3, 5, 7),
    line(6, 2, 39),
    line(4, 5, 43),
    line(4, 6, 75),
    line(5, 7, 139),
    line(5, 8, 267),
    line(6, 8, 523),
    line(7, 9, 779),
    line(6, 11, 1291),
    line(9, 32, -32),
    line(9, 32, 3339),
    line(2, 0, 0),
];

const TABLE_LINE_10: [TableLine; 21] = [
    line(7, 4, -21),
    line(8, 0, -5),
    line(7, 0, -4),
    line(5, 0, -3),
    line(2, 2, -2),
    line(5, 0, 2),
    line(6, 0, 3),
    line(7, 0, 4),
    line(8, 0, 5),
    line(2, 6, 6),
    line(5, 5, 70),
    line(6, 5, 102),
    line(6, 6, 134),
    line(6, 7, 198),
    line(6, 8, 326),
    line(6, 9, 582),
    line(6, 10, 1094),
    line(7, 11, 2118),
    line(8, 32, -22),
    line(8, 32, 4166),
    line(2, 0, 0),
];

const TABLE_LINE_11: [TableLine; 14] = [
    line(1, 0, 1),
    line(2, 1, 2),
    line(4, 0, 4),
    line(4, 1, 5),
    line(5, 1, 7),
    line(5, 2, 9),
    line(6, 2, 13),
    line(7, 2, 17),
    line(7, 3, 21),
    line(7, 4, 29),
    line(7, 5, 45),
    line(7, 6, 77),
    line(0, 32, 0),
    line(7, 32, 141),
];

const TABLE_LINE_12: [TableLine; 14] = [
    line(1, 0, 1),
    line(2, 0, 2),
    line(3, 1, 3),
    line(5, 0, 5),
    line(5, 1, 6),
    line(6, 1, 8),
    line(7, 0, 10),
    line(7, 1, 11),
    line(7, 2, 13),
    line(7, 3, 17),
    line(7, 4, 25),
    line(8, 5, 41),
    line(0, 32, 0),
    line(8, 32, 73),
];

const TABLE_LINE_13: [TableLine; 14] = [
    line(1, 0, 1),
    line(3, 0, 2),
    line(4, 0, 3),
    line(5, 0, 4),
    line(4, 1, 5),
    line(3, 3, 7),
    line(6, 1, 15),
    line(6, 2, 17),
    line(6, 3, 21),
    line(6, 4, 29),
    line(6, 5, 45),
    line(7, 6, 77),
    line(0, 32, 0),
    line(7, 32, 141),
];

const TABLE_LINE_14: [TableLine; 7] = [
    line(3, 0, -2),
    line(3, 0, -1),
    line(1, 0, 0),
    line(3, 0, 1),
    line(3, 0, 2),
    line(0, 32, -3),
    line(0, 32, 3),
];

const TABLE_LINE_15: [TableLine; 13] = [
    line(7, 4, -24),
    line(6, 2, -8),
    line(5, 1, -4),
    line(4, 0, -2),
    line(3, 0, -1),
    line(1, 0, 0),
    line(3, 0, 1),
    line(4, 0, 2),
    line(5, 1, 3),
    line(6, 2, 5),
    line(7, 4, 9),
    line(7, 32, -25),
    line(7, 32, 25),
];

const fn standard(htoob: bool, lines: &'static [TableLine]) -> StandardTable {
    StandardTable { htoob, lines }
}

/// `kHuffmanTables`
const HUFFMAN_TABLES: [StandardTable; HuffmanTable::NUM_HUFFMAN_TABLES] = [
    standard(false, &[]), // Zero dummy to preserve indexing.
    standard(false, &TABLE_LINE_1),
    standard(true, &TABLE_LINE_2),
    standard(true, &TABLE_LINE_3),
    standard(false, &TABLE_LINE_4),
    standard(false, &TABLE_LINE_5),
    standard(false, &TABLE_LINE_6),
    standard(false, &TABLE_LINE_7),
    standard(true, &TABLE_LINE_8),
    standard(true, &TABLE_LINE_9),
    standard(true, &TABLE_LINE_10),
    standard(false, &TABLE_LINE_11),
    standard(false, &TABLE_LINE_12),
    standard(false, &TABLE_LINE_13),
    standard(false, &TABLE_LINE_14),
    standard(false, &TABLE_LINE_15),
];

/// `CJBig2_HuffmanTable`: a Huffman table as Annex B describes it, with the
/// codes assigned (B.3) and an index to find a line by its code.
#[derive(Debug, Default)]
pub struct HuffmanTable {
    ok: bool,
    htoob: bool,
    ntemp: u32,
    codes: Vec<HuffmanCode>,
    rangelen: Vec<i32>,
    rangelow: Vec<i32>,
    // Index for `find_line()`. The first three are indexed by code length and
    // have `max_codelen` + 1 entries.
    max_codelen: u32,
    first_codes: Vec<u32>,
    code_counts: Vec<u32>,
    first_line_indices: Vec<u32>,
    // Line indices ordered by code length, then by line index. Lines without a
    // code, i.e. with a code length of zero, are not in here.
    lines_by_length: Vec<u32>,
}

impl HuffmanTable {
    /// `kNumHuffmanTables`
    pub const NUM_HUFFMAN_TABLES: usize = 16;

    /// `CJBig2_HuffmanTable(size_t idx)`: the standard table B.`idx`, for
    /// `idx` from 1 to 15.
    pub fn new_standard(idx: usize) -> Self {
        let mut table = Self::default();
        // An index outside the tables leaves the table not OK, where C++
        // reads out of bounds.
        if let Some(standard) = HUFFMAN_TABLES.get(idx) {
            table.ok = table.parse_from_table(standard.htoob, standard.lines);
            debug_assert!(table.ok);
        }
        table
    }

    /// `CJBig2_HuffmanTable(CJBig2_BitStream* pStream)`: a table from a code
    /// table segment (B.2).
    pub fn new_from_stream(stream: &mut BitStream) -> Self {
        let mut table = Self::default();
        table.ok = table.parse_from_coded_buffer(stream);
        table
    }

    /// `CJBig2_HuffmanTable(pdfium::span<uint8_t> prefix_lengths)`: a table
    /// that maps a canonical code with length `prefix_lengths[i]` to `i`.
    pub fn new_from_prefix_lengths(prefix_lengths: &[u8]) -> Self {
        let mut lines: Vec<TableLine> = prefix_lengths
            .iter()
            .enumerate()
            .map(|(i, &length)| line(length, 0, i as i32))
            .collect();
        // Dummy open-ended intervals:
        lines.push(line(0, 0, 0));
        lines.push(line(0, 0, 0));
        let mut table = Self::default();
        table.ok = table.parse_from_table(false, &lines);
        table
    }

    /// `IsHTOOB`
    pub fn is_htoob(&self) -> bool {
        self.htoob
    }

    /// `Size`
    pub fn size(&self) -> u32 {
        self.ntemp
    }

    /// `GetCODES`
    pub fn get_codes(&self) -> &[HuffmanCode] {
        &self.codes
    }

    /// `GetRANGELEN`
    pub fn get_rangelen(&self) -> &[i32] {
        &self.rangelen
    }

    /// `GetRANGELOW`
    pub fn get_rangelow(&self) -> &[i32] {
        &self.rangelow
    }

    /// `IsOK`
    pub fn is_ok(&self) -> bool {
        self.ok
    }

    /// `MaxCodeLen`
    pub fn max_code_len(&self) -> u32 {
        self.max_codelen
    }

    /// `FindLine`: the index of the line whose code has `codelen` bits and
    /// the value `code`, if there is one.
    pub fn find_line(&self, codelen: u32, code: u32) -> Option<u32> {
        if codelen > self.max_codelen {
            return None;
        }
        let first_code = *self.first_codes.get(codelen as usize)?;
        if code < first_code {
            return None;
        }
        let rank = code - first_code;
        if rank >= *self.code_counts.get(codelen as usize)? {
            return None;
        }
        let first_line_index = *self.first_line_indices.get(codelen as usize)?;
        self.lines_by_length
            .get((first_line_index + rank) as usize)
            .copied()
    }

    /// `ParseFromTable`
    fn parse_from_table(&mut self, htoob: bool, lines: &[TableLine]) -> bool {
        self.htoob = htoob;
        self.ntemp = lines.len() as u32;
        self.codes = lines
            .iter()
            .map(|line| HuffmanCode {
                codelen: u32::from(line.preflen),
                code: 0,
            })
            .collect();
        self.rangelen = lines.iter().map(|line| i32::from(line.rangelen)).collect();
        self.rangelow = lines.iter().map(|line| line.rangelow).collect();
        self.assign_codes_and_build_index()
    }

    /// `ParseFromCodedBuffer`
    fn parse_from_coded_buffer(&mut self, stream: &mut BitStream) -> bool {
        let Some(temp) = stream.read_1_byte() else {
            return false;
        };
        self.htoob = (temp & 0x01) != 0;
        let htps = u32::from((temp >> 1) & 0x07) + 1;
        let htrs = u32::from((temp >> 4) & 0x07) + 1;
        let (Some(htlow), Some(hthigh)) = (stream.read_integer(), stream.read_integer()) else {
            return false;
        };

        let low = htlow as i32;
        let high = hthigh as i32;
        if low > high {
            return false;
        }

        self.extend_buffers(false);
        // FX_SAFE_INT32
        let mut cur_low = low;
        loop {
            let n = self.ntemp as usize;
            let Some(codelen) = stream.read_n_bits(htps) else {
                return false;
            };
            self.codes[n].codelen = codelen;
            let Some(rangelen) = stream.read_n_bits(htrs) else {
                return false;
            };
            self.rangelen[n] = rangelen as i32;
            self.rangelow[n] = cur_low;

            // HTRS is at most 8 bits, but keep the check.
            if self.rangelen[n] >= 32 {
                return false;
            }

            let Some(next_low) = cur_low.checked_add(1 << self.rangelen[n]) else {
                return false;
            };
            cur_low = next_low;
            self.extend_buffers(true);
            if cur_low >= high {
                break;
            }
        }

        let n = self.ntemp as usize;
        let Some(codelen) = stream.read_n_bits(htps) else {
            return false;
        };
        self.codes[n].codelen = codelen;
        self.rangelen[n] = 32;
        if low == i32::MIN {
            return false;
        }

        self.rangelow[n] = low - 1;
        self.extend_buffers(true);

        let n = self.ntemp as usize;
        let Some(codelen) = stream.read_n_bits(htps) else {
            return false;
        };
        self.codes[n].codelen = codelen;
        self.rangelen[n] = 32;
        self.rangelow[n] = high;
        self.extend_buffers(true);

        if self.htoob {
            let n = self.ntemp as usize;
            let Some(codelen) = stream.read_n_bits(htps) else {
                return false;
            };
            self.codes[n].codelen = codelen;
            self.ntemp += 1;
        }

        self.assign_codes_and_build_index()
    }

    /// `AssignCodesAndBuildIndex`
    fn assign_codes_and_build_index(&mut self) -> bool {
        self.max_codelen = self
            .codes
            .iter()
            .map(|code| code.codelen)
            .max()
            .unwrap_or(0);

        // A code length is at most 255: it is a `uint8_t` in a table line and
        // eight bits at most in a coded table.
        let table_size = self.max_codelen as usize + 1;
        self.code_counts = vec![0; table_size];
        for code in &self.codes {
            self.code_counts[code.codelen as usize] += 1;
        }
        self.code_counts[0] = 0;

        self.first_codes = vec![0; table_size];
        self.first_line_indices = vec![0; table_size];
        // FX_SAFE_UINT32
        let mut first_code: u32 = 0;
        let mut next_line_index: u32 = 0;
        for codelen in 1..=self.max_codelen as usize {
            // `+=` and then `<<= 1`, both checked; the shift is valid for as
            // long as no bit is lost.
            let Some(next) = first_code
                .checked_add(self.code_counts[codelen - 1])
                .and_then(|v| v.checked_mul(2))
            else {
                return false;
            };
            first_code = next;
            self.first_codes[codelen] = first_code;
            self.first_line_indices[codelen] = next_line_index;
            next_line_index += self.code_counts[codelen];
        }

        // One pass over the lines assigns the codes and fills the index, with
        // `filled` as the per length cursor.
        self.lines_by_length = vec![0; next_line_index as usize];
        let mut filled = vec![0u32; table_size];
        for i in 0..self.codes.len() {
            let codelen = self.codes[i].codelen as usize;
            if codelen == 0 {
                continue;
            }
            // Wraps where the codes of a length run past 32 bits, as the
            // `uint32_t` sum does in C++; such a table decodes nothing useful.
            self.codes[i].code = self.first_codes[codelen].wrapping_add(filled[codelen]);
            self.lines_by_length[(self.first_line_indices[codelen] + filled[codelen]) as usize] =
                i as u32;
            filled[codelen] += 1;
        }
        true
    }

    /// `ExtendBuffers`
    fn extend_buffers(&mut self, increment: bool) {
        if increment {
            self.ntemp += 1;
        }

        let mut size = self.codes.len();
        if (self.ntemp as usize) < size {
            return;
        }

        size += 16;
        debug_assert!((self.ntemp as usize) < size);
        self.codes.resize(size, HuffmanCode::default());
        self.rangelen.resize(size, 0);
        self.rangelow.resize(size, 0);
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;

    /// The codes of a table as "PREFLEN/code" strings, assigned the way
    /// B.3 says, written independently of the index the table builds.
    fn reference_codes(preflens: &[u32]) -> Vec<Option<u32>> {
        let max = preflens.iter().copied().max().unwrap_or(0);
        let mut lencount = vec![0u32; max as usize + 1];
        for &len in preflens {
            lencount[len as usize] += 1;
        }
        let mut firstcode = vec![0u32; max as usize + 1];
        lencount[0] = 0;
        let mut codes = vec![None; preflens.len()];
        for curlen in 1..=max as usize {
            firstcode[curlen] = (firstcode[curlen - 1] + lencount[curlen - 1]) << 1;
            let mut curcode = firstcode[curlen];
            for (i, &len) in preflens.iter().enumerate() {
                if len as usize == curlen {
                    codes[i] = Some(curcode);
                    curcode += 1;
                }
            }
        }
        codes
    }

    #[test]
    fn standard_tables_are_ok_and_prefix_free() {
        assert_eq!(HUFFMAN_TABLES.len(), HuffmanTable::NUM_HUFFMAN_TABLES);
        for (idx, standard) in HUFFMAN_TABLES.iter().enumerate().skip(1) {
            let table = HuffmanTable::new_standard(idx);
            assert!(table.is_ok(), "table {idx}");
            assert_eq!(table.size() as usize, standard.lines.len());
            assert_eq!(table.is_htoob(), standard.htoob);

            let preflens: Vec<u32> = table.get_codes().iter().map(|c| c.codelen).collect();
            let reference = reference_codes(&preflens);
            let mut kraft = 0u64;
            for (i, code) in table.get_codes().iter().enumerate() {
                if code.codelen == 0 {
                    continue;
                }
                assert_eq!(Some(code.code), reference[i], "table {idx} line {i}");
                assert_eq!(
                    table.find_line(code.codelen, code.code),
                    Some(i as u32),
                    "table {idx} line {i}"
                );
                kraft += 1u64 << (16 - code.codelen);
            }
            // Every standard table is a complete prefix code.
            assert_eq!(kraft, 1 << 16, "table {idx}");
        }
    }

    #[test]
    fn standard_table_1_codes() {
        // Table B.1: 0, 10, 110, (no lower range), 111.
        let table = HuffmanTable::new_standard(1);
        let codes: Vec<(u32, u32)> = table
            .get_codes()
            .iter()
            .map(|c| (c.codelen, c.code))
            .collect();
        assert_eq!(codes, [(1, 0), (2, 2), (3, 6), (0, 0), (3, 7)]);
        assert_eq!(table.get_rangelen(), [4, 8, 16, 32, 32]);
        assert_eq!(table.get_rangelow(), [0, 16, 272, -1, 65808]);
        assert_eq!(table.max_code_len(), 3);
        assert_eq!(table.find_line(1, 1), None);
        assert_eq!(table.find_line(3, 5), None);
        assert_eq!(table.find_line(4, 0), None);
        assert_eq!(table.find_line(0, 0), None);
    }

    #[test]
    fn standard_table_index_out_of_range() {
        assert!(!HuffmanTable::new_standard(16).is_ok());
        // The dummy at index 0 parses as an empty table.
        let empty = HuffmanTable::new_standard(0);
        assert_eq!(empty.size(), 0);
        assert_eq!(empty.find_line(1, 0), None);
    }

    #[test]
    fn prefix_lengths_table() {
        // Lengths 2, 1, 0, 3, 3 give the codes 10, 0, -, 110, 111.
        let table = HuffmanTable::new_from_prefix_lengths(&[2, 1, 0, 3, 3]);
        assert!(table.is_ok());
        assert!(!table.is_htoob());
        assert_eq!(table.size(), 7);
        assert_eq!(table.find_line(1, 0), Some(1));
        assert_eq!(table.find_line(2, 2), Some(0));
        assert_eq!(table.find_line(3, 6), Some(3));
        assert_eq!(table.find_line(3, 7), Some(4));
        assert_eq!(table.find_line(2, 3), None);
        assert_eq!(table.get_rangelow()[..5], [0, 1, 2, 3, 4]);

        let empty = HuffmanTable::new_from_prefix_lengths(&[]);
        assert!(empty.is_ok());
        assert_eq!(empty.size(), 2);
        assert_eq!(empty.max_code_len(), 0);
    }

    /// Writes bit fields most significant bit first.
    struct BitWriter {
        bytes: Vec<u8>,
        bits: u32,
    }

    impl BitWriter {
        fn new() -> Self {
            Self {
                bytes: Vec::new(),
                bits: 0,
            }
        }

        fn put(&mut self, value: u32, count: u32) {
            for k in (0..count).rev() {
                if self.bits.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                let bit = ((value >> k) & 1) as u8;
                *self.bytes.last_mut().unwrap() |= bit << (7 - self.bits % 8);
                self.bits += 1;
            }
        }
    }

    #[test]
    fn coded_table() {
        // The example table of B.2 in spirit: HTOOB = 1, HTPS = 3, HTRS = 4,
        // HTLOW = -8, HTHIGH = 8, two lines of RANGELEN 3, then the lower
        // range, the upper range and OOB.
        let mut w = BitWriter::new();
        w.put(1 | (2 << 1) | (3 << 4), 8);
        w.put((-8i32) as u32, 32);
        w.put(8, 32);
        w.put(2, 3); // PREFLEN of [-8, 0)
        w.put(3, 4); // RANGELEN
        w.put(1, 3); // PREFLEN of [0, 8)
        w.put(3, 4); // RANGELEN
        w.put(3, 3); // lower range
        w.put(4, 3); // upper range
        w.put(4, 3); // OOB
        let mut stream = BitStream::new(&w.bytes, 0);
        let table = HuffmanTable::new_from_stream(&mut stream);
        assert!(table.is_ok());
        assert!(table.is_htoob());
        assert_eq!(table.size(), 5);
        // The buffers grow in steps of 16 and are not cut back.
        assert_eq!(table.get_codes().len(), 16);
        assert_eq!(table.get_rangelen()[..5], [3, 3, 32, 32, 0]);
        assert_eq!(table.get_rangelow()[..5], [-8, 0, -9, 8, 0]);
        let codes: Vec<(u32, u32)> = table.get_codes()[..5]
            .iter()
            .map(|c| (c.codelen, c.code))
            .collect();
        // 1 bit: 0; 2 bits: 10; 3 bits: 110; 4 bits: 1110, 1111.
        assert_eq!(codes, [(2, 2), (1, 0), (3, 6), (4, 14), (4, 15)]);
        assert_eq!(table.find_line(4, 15), Some(4));
    }

    #[test]
    fn coded_table_errors() {
        // Truncated at every length: never OK, never a panic.
        let mut w = BitWriter::new();
        w.put(1 | (2 << 1) | (3 << 4), 8);
        w.put((-8i32) as u32, 32);
        w.put(8, 32);
        w.put(2, 3);
        w.put(3, 4);
        w.put(1, 3);
        w.put(3, 4);
        w.put(3, 3);
        w.put(4, 3);
        w.put(4, 3);
        for len in 0..w.bytes.len() {
            let mut stream = BitStream::new(&w.bytes[..len], 0);
            let table = HuffmanTable::new_from_stream(&mut stream);
            assert!(!table.is_ok(), "length {len}");
        }

        // HTLOW above HTHIGH.
        let mut w = BitWriter::new();
        w.put(0, 8);
        w.put(5, 32);
        w.put(4, 32);
        w.put(0, 32);
        let mut stream = BitStream::new(&w.bytes, 0);
        assert!(!HuffmanTable::new_from_stream(&mut stream).is_ok());

        // HTLOW = INT_MIN has no lower range.
        let mut w = BitWriter::new();
        w.put(7 << 4, 8); // HTPS = 1, HTRS = 8
        w.put(i32::MIN as u32, 32);
        w.put((i32::MIN + 1) as u32, 32);
        w.put(1, 1);
        w.put(0, 8);
        w.put(1, 1);
        w.put(1, 1);
        w.put(0, 16);
        let mut stream = BitStream::new(&w.bytes, 0);
        assert!(!HuffmanTable::new_from_stream(&mut stream).is_ok());

        // A range that runs past INT_MAX.
        let mut w = BitWriter::new();
        w.put(7 << 4, 8); // HTPS = 1, HTRS = 8
        w.put((i32::MAX - 1) as u32, 32);
        w.put(i32::MAX as u32, 32);
        w.put(1, 1);
        w.put(31, 8);
        w.put(0, 32);
        let mut stream = BitStream::new(&w.bytes, 0);
        assert!(!HuffmanTable::new_from_stream(&mut stream).is_ok());
    }

    #[test]
    fn code_space_overflow() {
        // A code of one bit pushes the first code of length 33 out of 32 bits.
        assert!(!HuffmanTable::new_from_prefix_lengths(&[1, 40]).is_ok());
        // Without it the long codes start at zero and the table stands.
        let table = HuffmanTable::new_from_prefix_lengths(&[40; 3]);
        assert!(table.is_ok());
        assert_eq!(table.max_code_len(), 40);
        assert_eq!(table.find_line(40, 2), Some(2));
    }
}
