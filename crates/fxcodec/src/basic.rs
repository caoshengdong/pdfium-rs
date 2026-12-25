// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxcodec/basic/basicmodule.cpp, basicmodule.h

//! `BasicModule`: the RunLengthDecode filter by row.
//!
//! `RunLengthEncode` and `A85Encode` are encoders and are left out; the
//! tests keep a copy of the first to make their input.

use crate::scanlinedecoder::{ScanlineDecoder, ScanlineDecoderBase};

/// `RLScanlineDecoder`
struct RlScanlineDecoder<S> {
    base: ScanlineDecoderBase,
    scanline: Vec<u8>,
    src_buf: S,
    line_bytes: usize,
    src_offset: usize,
    eod: bool,
    operator: u8,
}

impl<S: AsRef<[u8]>> RlScanlineDecoder<S> {
    /// `RLScanlineDecoder::RLScanlineDecoder` and `RLScanlineDecoder::Create`
    fn create(src_buf: S, width: i32, height: i32, n_comps: i32, bpc: i32) -> Option<Self> {
        // Aligning the pitch to 4 bytes requires an integer overflow check.
        let bits = u32::try_from(width)
            .ok()?
            .checked_mul(u32::try_from(n_comps).ok()?)?
            .checked_mul(u32::try_from(bpc).ok()?)?;
        let pitch = (bits.checked_add(31)? / 32).checked_mul(4)?;
        // Overflow should already have been checked before this is called.
        let line_bytes = bits.div_ceil(8) as usize;
        let mut scanline = Vec::new();
        scanline.try_reserve_exact(pitch as usize).ok()?;
        scanline.resize(pitch as usize, 0);
        let mut base = ScanlineDecoderBase::default();
        base.orig_width = width;
        base.output_width = width;
        base.orig_height = height;
        base.output_height = height;
        base.comps = n_comps;
        base.bpc = bpc;
        base.pitch = pitch;
        let decoder = Self {
            base,
            scanline,
            src_buf,
            line_bytes,
            src_offset: 0,
            eod: false,
            operator: 0,
        };
        decoder.check_dest_size().then_some(decoder)
    }

    /// `RLScanlineDecoder::CheckDestSize`: whether the data decodes to at
    /// least the bytes of the image.
    fn check_dest_size(&self) -> bool {
        let src_buf = self.src_buf.as_ref();
        let mut i = 0usize;
        let mut dest_size: u32 = 0;
        while let Some(&byte) = src_buf.get(i) {
            if byte < 128 {
                let old_size = dest_size;
                dest_size = dest_size.wrapping_add(u32::from(byte) + 1);
                if dest_size < old_size {
                    return false;
                }
                i += usize::from(byte) + 2;
            } else if byte > 128 {
                let old_size = dest_size;
                dest_size = dest_size.wrapping_add(257 - u32::from(byte));
                if dest_size < old_size {
                    return false;
                }
                i += 2;
            } else {
                break;
            }
        }
        // `FX_SAFE_UINT32 bytes = line_bytes_; bytes *= orig_height_;`
        let bytes = u32::try_from(self.line_bytes).ok().and_then(|line_bytes| {
            line_bytes.checked_mul(u32::try_from(self.base.orig_height).ok()?)
        });
        bytes.is_some_and(|bytes| bytes <= dest_size)
    }

    /// `RLScanlineDecoder::GetNextOperator`
    fn get_next_operator(&mut self) {
        let src_buf = self.src_buf.as_ref();
        let Some(&operator) = src_buf.get(self.src_offset) else {
            self.operator = 128;
            return;
        };
        self.operator = operator;
        self.src_offset += 1;
    }

    /// `RLScanlineDecoder::UpdateOperator`
    fn update_operator(&mut self, used_bytes: u8) {
        if used_bytes == 0 {
            return;
        }
        if self.operator < 128 {
            if u32::from(used_bytes) == u32::from(self.operator) + 1 {
                self.src_offset += usize::from(used_bytes);
                self.get_next_operator();
                return;
            }
            self.operator = self.operator.wrapping_sub(used_bytes);
            self.src_offset += usize::from(used_bytes);
            if self.src_offset >= self.src_buf.as_ref().len() {
                self.operator = 128;
            }
            return;
        }
        // 257 - operator_, in a `uint8_t`: 129 to 255 give 128 to 2.
        let count = (257 - u32::from(self.operator)) as u8;
        if used_bytes == count {
            self.src_offset += 1;
            self.get_next_operator();
            return;
        }
        let count = count.wrapping_sub(used_bytes);
        self.operator = (257 - u32::from(count)) as u8;
    }
}

impl<S: AsRef<[u8]>> ScanlineDecoder for RlScanlineDecoder<S> {
    fn base(&self) -> &ScanlineDecoderBase {
        &self.base
    }

    fn base_mut(&mut self) -> &mut ScanlineDecoderBase {
        &mut self.base
    }

    /// `RLScanlineDecoder::Rewind`
    fn rewind(&mut self) -> bool {
        self.scanline.fill(0);
        self.src_offset = 0;
        self.eod = false;
        self.operator = 0;
        true
    }

    /// `RLScanlineDecoder::GetNextLine`
    fn get_next_line(&mut self) -> bool {
        if self.src_offset == 0 {
            self.get_next_operator();
        } else if self.eod {
            return false;
        }
        self.scanline.fill(0);
        let mut col_pos: usize = 0;
        let mut eol = false;
        let src_len = self.src_buf.as_ref().len();
        while self.src_offset < src_len && !eol {
            if self.operator < 128 {
                let mut copy_len = usize::from(self.operator) + 1;
                if col_pos + copy_len >= self.line_bytes {
                    copy_len = self.line_bytes - col_pos;
                    eol = true;
                }
                if copy_len >= src_len - self.src_offset {
                    copy_len = src_len - self.src_offset;
                    self.eod = true;
                }
                let src_buf = self.src_buf.as_ref();
                self.scanline[col_pos..col_pos + copy_len]
                    .copy_from_slice(&src_buf[self.src_offset..self.src_offset + copy_len]);
                col_pos += copy_len;
                // At most 128.
                self.update_operator(copy_len as u8);
            } else if self.operator > 128 {
                let fill = self.src_buf.as_ref()[self.src_offset];
                let mut duplicate_len = 257 - usize::from(self.operator);
                if col_pos + duplicate_len >= self.line_bytes {
                    duplicate_len = self.line_bytes - col_pos;
                    eol = true;
                }
                self.scanline[col_pos..col_pos + duplicate_len].fill(fill);
                col_pos += duplicate_len;
                self.update_operator(duplicate_len as u8);
            } else {
                self.eod = true;
                break;
            }
        }
        true
    }

    fn line(&self) -> &[u8] {
        &self.scanline
    }

    /// `RLScanlineDecoder::GetSrcOffset`
    fn get_src_offset(&mut self) -> u32 {
        // The C++ `checked_cast`s; a source of 4 GiB is not possible in a PDF.
        u32::try_from(self.src_offset).unwrap_or(u32::MAX)
    }
}

/// `BasicModule::CreateRunLengthDecoder`: a row decoder for a RunLength image
/// of `width` by `height` pixels with `n_comps` components of `bpc` bits.
///
/// `src_buf` may own the data or borrow it. `None` if the size of a row
/// overflows or the data is too short for the image.
pub fn create_run_length_decoder<'a, S: AsRef<[u8]> + 'a>(
    src_buf: S,
    width: i32,
    height: i32,
    n_comps: i32,
    bpc: i32,
) -> Option<Box<dyn ScanlineDecoder + 'a>> {
    let decoder = RlScanlineDecoder::create(src_buf, width, height, n_comps, bpc)?;
    Some(Box::new(decoder))
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcodec/basic/rle_unittest.cpp

    use super::*;

    /// `BasicModule::RunLengthEncode`, kept for the tests.
    fn run_length_encode(src_span: &[u8]) -> Vec<u8> {
        if src_span.is_empty() {
            return Vec::new();
        }

        // Handle edge case.
        if src_span.len() == 1 {
            return vec![0, src_span[0], 128];
        }

        // Worst case: 1 nonmatch, 2 match, 1 nonmatch, 2 match, etc. This becomes
        // 4 output chars for every 3 input, plus up to 4 more for the 1-2 chars
        // rounded off plus the terminating character.
        let estimated_size = src_span.len().div_ceil(3) * 4 + 1;
        let mut result = vec![0u8; estimated_size];

        // Set up span and counts.
        let mut pos = 0usize;
        let mut run_start = 0usize;
        let mut run_end = 1usize;
        let mut x = src_span[run_start];
        let mut y = src_span[run_end];
        while run_end < src_span.len() {
            let max_len = 128.min(src_span.len() - run_start);
            while x == y && (run_end - run_start < max_len - 1) {
                run_end += 1;
                y = src_span[run_end];
            }

            // Reached end with matched run. Update variables to expected values.
            if x == y {
                run_end += 1;
                if run_end < src_span.len() {
                    y = src_span[run_end];
                }
            }
            if run_end - run_start > 1 {
                // Matched run but not at end of input.
                result[pos] = (257 - (run_end - run_start)) as u8;
                result[pos + 1] = x;
                x = y;
                run_start = run_end;
                run_end += 1;
                if run_end < src_span.len() {
                    y = src_span[run_end];
                }
                pos += 2;
                continue;
            }
            // Mismatched run
            while x != y && run_end <= run_start + max_len {
                result[pos + run_end - run_start] = x;
                x = y;
                run_end += 1;
                if run_end == src_span.len() {
                    if run_end <= run_start + max_len {
                        result[pos + run_end - run_start] = x;
                        run_end += 1;
                    }
                    break;
                }
                y = src_span[run_end];
            }
            result[pos] = (run_end - run_start - 2) as u8;
            pos += run_end - run_start;
            run_start = run_end - 1;
        }
        if run_start < src_span.len() {
            // 1 leftover character
            result[pos] = 0;
            result[pos + 1] = x;
            pos += 2;
        }
        result[pos] = 128;
        let new_size = 1 + pos;
        assert!(new_size <= result.len());
        result.truncate(new_size);
        result
    }

    /// `RunLengthDecode` of core/fpdfapi/parser/fpdf_parser_decode.cpp, which
    /// the PDFium tests use to read back what the encoder made. Only the
    /// data.
    fn run_length_decode(src_span: &[u8]) -> Vec<u8> {
        let mut dest_buf = Vec::new();
        let mut i = 0;
        while i < src_span.len() {
            if src_span[i] == 128 {
                break;
            }

            if src_span[i] < 128 {
                let copy_len = usize::from(src_span[i]) + 1;
                let buf_left = src_span.len() - i - 1;
                let copy_len = copy_len.min(buf_left);
                dest_buf.extend_from_slice(&src_span[i + 1..i + 1 + copy_len]);
                i += copy_len + 1;
                continue;
            }

            let fill = if i + 1 < src_span.len() {
                src_span[i + 1]
            } else {
                0
            };
            let fill_size = 257 - usize::from(src_span[i]);
            dest_buf.extend(std::iter::repeat_n(fill, fill_size));
            i += 2;
        }
        dest_buf
    }

    #[test]
    fn rle_empty_input() {
        assert!(run_length_encode(&[]).is_empty());
    }

    // Check length 1 input works. Check terminating character is applied.
    #[test]
    fn rle_short_input() {
        let src_buf = [1u8];
        let dest_buf = run_length_encode(&src_buf);
        assert_eq!(3, dest_buf.len());
        assert_eq!(0, dest_buf[0]);
        assert_eq!(1, dest_buf[1]);
        assert_eq!(128, dest_buf[2]);
    }

    // Check a few basic cases (2 matching runs in a row, matching run followed
    // by a non-matching run, and non-matching run followed by a matching run).
    #[test]
    fn rle_normal_inputs() {
        {
            // Case 1: Match, match
            let src_buf_1 = [2u8, 2, 2, 2, 4, 4, 4, 4, 4, 4];
            let dest_buf = run_length_encode(&src_buf_1);
            assert_eq!(run_length_decode(&dest_buf), src_buf_1);
        }
        {
            // Case 2: Match, non-match
            let src_buf_2 = [2u8, 2, 2, 2, 1, 2, 3, 4, 5, 6];
            let dest_buf = run_length_encode(&src_buf_2);
            assert_eq!(run_length_decode(&dest_buf), src_buf_2);
        }
        {
            // Case 3: Non-match, match
            let src_buf_3 = [1u8, 2, 3, 4, 5, 3, 3, 3, 3, 3];
            let dest_buf = run_length_encode(&src_buf_3);
            assert_eq!(run_length_decode(&dest_buf), src_buf_3);
        }
    }

    // Check that runs longer than 128 are broken up properly, both matched and
    // non-matched.
    #[test]
    fn rle_full_length_inputs() {
        {
            // Case 1: Match, match
            let mut src_buf_1 = [0u8; 260];
            src_buf_1[0] = 1;
            let dest_buf = run_length_encode(&src_buf_1);
            assert_eq!(run_length_decode(&dest_buf), src_buf_1);
        }
        {
            // Case 2: Match, non-match
            let mut src_buf_2 = [0u8; 260];
            src_buf_2[0] = 2;
            for (i, byte) in src_buf_2.iter_mut().enumerate().skip(128) {
                *byte = (i - 125) as u8;
            }
            let dest_buf = run_length_encode(&src_buf_2);
            assert_eq!(run_length_decode(&dest_buf), src_buf_2);
        }
        {
            // Case 3: Non-match, match
            let mut src_buf_3 = [0u8; 260];
            for (i, byte) in src_buf_3.iter_mut().enumerate().take(128) {
                *byte = i as u8;
            }
            let dest_buf = run_length_encode(&src_buf_3);
            assert_eq!(run_length_decode(&dest_buf), src_buf_3);
        }
        {
            // Case 4: Non-match, non-match
            let mut src_buf_4 = [0u8; 260];
            for (i, byte) in src_buf_4.iter_mut().enumerate() {
                *byte = i as u8;
            }
            let dest_buf = run_length_encode(&src_buf_4);
            assert_eq!(run_length_decode(&dest_buf), src_buf_4);
        }
    }

    // Check that trailing leftover unmatched characters following matched runs
    // are encoded properly.
    #[test]
    fn rle_leftover_character() {
        let src_buf = [1u8, 1, 2];
        let dest_buf = run_length_encode(&src_buf);
        assert_eq!(run_length_decode(&dest_buf), src_buf);
    }

    #[test]
    fn rle_scanline_decoder() {
        let src_buf = [1u8, 1, 2];
        let encoded = run_length_encode(&src_buf);
        let mut decoder = create_run_length_decoder(&encoded[..], 3, 1, 1, 8).unwrap();
        assert_eq!(3, decoder.get_width());
        assert_eq!(1, decoder.get_height());
        let line = decoder.get_scanline(0);
        assert!(!line.is_empty());
        assert_eq!(line[..3], src_buf);
        assert!(decoder.get_src_offset() > 0);
    }

    // The tests below are not in PDFium.

    fn test_image(len: usize) -> Vec<u8> {
        let mut state = 7u32;
        let mut data = Vec::new();
        while data.len() < len {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let run = (state >> 16) % 200 + 1;
            let value = (state >> 8) as u8;
            if state & 1 == 0 {
                data.extend(std::iter::repeat_n(value, run as usize));
            } else {
                data.extend((0..run).map(|i| value.wrapping_add((i as u8).wrapping_mul(3))));
            }
        }
        data.truncate(len);
        data
    }

    #[test]
    fn scanline_decoder_rows() {
        // Runs and copies crossing the ends of rows; 3 components of 8 bits,
        // rows of 30 bytes in a pitch of 32.
        let width = 10;
        let height = 200;
        let data = test_image(30 * 200);
        let encoded = run_length_encode(&data);
        assert_eq!(run_length_decode(&encoded), data);
        let mut decoder = create_run_length_decoder(encoded.clone(), width, height, 3, 8).unwrap();
        assert_eq!(decoder.get_pitch(), 32);
        assert_eq!(decoder.count_comps(), 3);
        assert_eq!(decoder.get_bpc(), 8);
        for row in 0..200usize {
            let line = decoder.get_scanline(row as i32);
            assert_eq!(line.len(), 32);
            assert_eq!(line[..30], data[row * 30..(row + 1) * 30], "row {row}");
            assert_eq!(line[30..], [0, 0]);
        }
        assert!(decoder.get_src_offset() as usize >= encoded.len() - 1);
        // After the end of the data: the end of data marker was read with
        // the last row, so there is nothing left to see it by, and the rows
        // are zeros, as in PDFium.
        assert_eq!(decoder.get_scanline(200), [0u8; 32]);
        assert_eq!(decoder.get_scanline(201), [0u8; 32]);
        assert_eq!(decoder.get_src_offset() as usize, encoded.len());
        // Rewinding.
        assert_eq!(decoder.get_scanline(17)[..30], data[17 * 30..18 * 30]);
    }

    #[test]
    fn scanline_decoder_one_bit() {
        // 12 pixels of 1 bit: rows of 2 bytes in a pitch of 4.
        let data = [0xf0, 0x30, 0xaa, 0x50, 0x01, 0x20];
        let encoded = run_length_encode(&data);
        let mut decoder = create_run_length_decoder(&encoded[..], 12, 3, 1, 1).unwrap();
        assert_eq!(decoder.get_scanline(0), [0xf0, 0x30, 0, 0]);
        assert_eq!(decoder.get_scanline(1), [0xaa, 0x50, 0, 0]);
        assert_eq!(decoder.get_scanline(2), [0x01, 0x20, 0, 0]);
    }

    #[test]
    fn create_checks_the_size() {
        let encoded = run_length_encode(&[1, 1, 2]);
        // Too little data for two rows.
        assert!(create_run_length_decoder(&encoded[..], 3, 2, 1, 8).is_none());
        assert!(create_run_length_decoder(&encoded[..], 4, 1, 1, 8).is_none());
        // Sizes that make no sense.
        assert!(create_run_length_decoder(&encoded[..], -3, 1, 1, 8).is_none());
        assert!(create_run_length_decoder(&encoded[..], 3, -1, 1, 8).is_none());
        assert!(create_run_length_decoder(&encoded[..], i32::MAX, 1, 4, 16).is_none());
        // No end of data marker, and a copy that runs past the end: counted
        // as what it promises, decoded as what there is.
        let mut decoder = create_run_length_decoder(&[5u8, 1, 2][..], 3, 2, 1, 8).unwrap();
        assert_eq!(decoder.get_scanline(0), [1, 2, 0, 0]);
        assert!(decoder.get_scanline(1).is_empty());
        // A run without its byte.
        let mut decoder = create_run_length_decoder(&[254u8][..], 3, 1, 1, 8).unwrap();
        assert_eq!(decoder.get_scanline(0), [0, 0, 0, 0]);
    }
}
