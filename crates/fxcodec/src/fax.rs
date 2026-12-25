// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/fax/faxmodule.cpp, faxmodule.h

//! `FaxModule`: the CCITTFaxDecode filter (ITU-T T.4 and T.6) by row, and the
//! Group 4 decoder JBIG2's MMR regions use.
//!
//! Rows are one bit per pixel, most significant bit first, a set bit being
//! white, unless `BlackIs1` turns that around. `FaxEncode` is left out.
//!
//! The C++ indexes its spans with `CHECK`ed bounds. They cannot be exceeded
//! as long as a row buffer holds `columns` bits, which the row decoder sees
//! to itself; [`fax_g4_decode`] takes the width and the pitch from its caller,
//! and where the two do not agree it reads bits outside the row as white and
//! does not write them.

use crate::fxcrt_standin::calculate_pitch32;
use crate::scanlinedecoder::{ScanlineDecoder, ScanlineDecoderBase};

/// `kFaxMaxImageDimension`: limit of image dimension. Use the same limit as
/// the JBIG2 codecs.
const FAX_MAX_IMAGE_DIMENSION: i32 = 65535;

/// `kFaxBpc`
const FAX_BPC: i32 = 1;
/// `kFaxComps`
const FAX_COMPS: i32 = 1;

/// `FindBit`: the position of the first bit with the value `bit` from
/// `start_pos` on, `max_pos` if there is none before it.
fn find_bit(data_buf: &[u8], max_pos: i32, mut start_pos: i32, bit: bool) -> i32 {
    // The C++ has `CHECK_GE(start_pos, 0)`; its callers pass `a0 + 1` or more.
    if start_pos < 0 || start_pos >= max_pos {
        return max_pos;
    }

    let bit_xor: u8 = if bit { 0x00 } else { 0xff };
    let bit_offset = start_pos % 8;
    if bit_offset != 0 {
        let byte_pos = start_pos / 8;
        let Some(&byte) = data_buf.get(byte_pos as usize) else {
            return max_pos;
        };
        let data = (byte ^ bit_xor) & (0xff >> bit_offset);
        if data != 0 {
            return byte_pos * 8 + data.leading_zeros() as i32;
        }
        start_pos += 7;
    }

    let max_byte = (max_pos + 7) / 8;
    let mut byte_pos = start_pos / 8;

    let word_xor: u32 = if bit { 0x0000_0000 } else { 0xffff_ffff };
    while byte_pos + 4 <= max_byte {
        let Some(bytes) = data_buf.get(byte_pos as usize..byte_pos as usize + 4) else {
            break;
        };
        let word = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) ^ word_xor;
        if word != 0 {
            return (byte_pos * 8 + word.leading_zeros() as i32).min(max_pos);
        }
        byte_pos += 4;
    }

    while byte_pos < max_byte {
        let Some(&byte) = data_buf.get(byte_pos as usize) else {
            break;
        };
        let data = byte ^ bit_xor;
        if data != 0 {
            return (byte_pos * 8 + data.leading_zeros() as i32).min(max_pos);
        }
        byte_pos += 1;
    }
    max_pos
}

/// `FaxG4FindB1B2`: the changing elements b1 and b2 on the reference line.
/// Returns `(b1, b2)`.
fn fax_g4_find_b1_b2(ref_buf: &[u8], columns: i32, a0: i32, a0color: bool) -> (i32, i32) {
    let mut first_bit = a0 < 0
        || ref_buf
            .get((a0 / 8) as usize)
            .is_none_or(|byte| byte & (1 << (7 - a0 % 8)) != 0);
    let mut b1 = find_bit(ref_buf, columns, a0 + 1, !first_bit);
    if b1 >= columns {
        return (columns, columns);
    }
    if first_bit == !a0color {
        b1 = find_bit(ref_buf, columns, b1 + 1, first_bit);
        first_bit = !first_bit;
    }
    if b1 >= columns {
        return (columns, columns);
    }
    let b2 = find_bit(ref_buf, columns, b1 + 1, first_bit);
    (b1, b2)
}

/// `FaxFillBits`: makes the bits from `startpos` to before `endpos` black.
fn fax_fill_bits(dest_buf: &mut [u8], columns: i32, startpos: i32, endpos: i32) {
    if columns <= 0 {
        return;
    }
    let startpos = startpos.max(0);
    let endpos = endpos.clamp(0, columns);
    if startpos >= endpos {
        return;
    }
    let first_byte = (startpos / 8) as usize;
    let last_byte = ((endpos - 1) / 8) as usize;
    if last_byte >= dest_buf.len() {
        return;
    }
    // The C++ subtracts each bit's value from the byte, which only clears the
    // bit if it was set; a bit that was black already borrows from the bits
    // above it. Kept as it is.
    if first_byte == last_byte {
        for i in startpos % 8..=(endpos - 1) % 8 {
            dest_buf[first_byte] = dest_buf[first_byte].wrapping_sub(1 << (7 - i));
        }
        return;
    }

    for i in startpos % 8..8 {
        dest_buf[first_byte] = dest_buf[first_byte].wrapping_sub(1 << (7 - i));
    }
    for i in 0..=(endpos - 1) % 8 {
        dest_buf[last_byte] = dest_buf[last_byte].wrapping_sub(1 << (7 - i));
    }
    if last_byte > first_byte + 1 {
        dest_buf[first_byte + 1..last_byte].fill(0);
    }
}

/// `NextBit`. The callers have checked that `*bitpos` is inside `src_buf`.
#[inline]
fn next_bit(src_buf: &[u8], bitpos: &mut u32) -> bool {
    let pos = *bitpos;
    *bitpos = bitpos.wrapping_add(1);
    src_buf
        .get((pos / 8) as usize)
        .is_some_and(|byte| byte & (1 << (7 - pos % 8)) != 0)
}

// The run length tables are a list of instructions, one group for each code
// length starting at 1 bit: the number of codes of that length, then for
// each of them the code, and the run length as two bytes, low byte first.
// 0xff ends the list.

/// `kFaxBlackRunIns`
#[rustfmt::skip]
const FAX_BLACK_RUN_INS: [u8; 326] = [
    0x00, 0x02, 0x02, 0x03, 0x00, 0x03, 0x02, 0x00, 0x02, 0x02, 0x01, 0x00,
    0x03, 0x04, 0x00, 0x02, 0x02, 0x06, 0x00, 0x03, 0x05, 0x00, 0x01, 0x03,
    0x07, 0x00, 0x02, 0x04, 0x09, 0x00, 0x05, 0x08, 0x00, 0x03, 0x04, 0x0a,
    0x00, 0x05, 0x0b, 0x00, 0x07, 0x0c, 0x00, 0x02, 0x04, 0x0d, 0x00, 0x07,
    0x0e, 0x00, 0x01, 0x18, 0x0f, 0x00, 0x05, 0x08, 0x12, 0x00, 0x0f, 0x40,
    0x00, 0x17, 0x10, 0x00, 0x18, 0x11, 0x00, 0x37, 0x00, 0x00, 0x0a, 0x08,
    0x00, 0x07, 0x0c, 0x40, 0x07, 0x0d, 0x80, 0x07, 0x17, 0x18, 0x00, 0x18,
    0x19, 0x00, 0x28, 0x17, 0x00, 0x37, 0x16, 0x00, 0x67, 0x13, 0x00, 0x68,
    0x14, 0x00, 0x6c, 0x15, 0x00, 0x36, 0x12, 0xc0, 0x07, 0x13, 0x00, 0x08,
    0x14, 0x40, 0x08, 0x15, 0x80, 0x08, 0x16, 0xc0, 0x08, 0x17, 0x00, 0x09,
    0x1c, 0x40, 0x09, 0x1d, 0x80, 0x09, 0x1e, 0xc0, 0x09, 0x1f, 0x00, 0x0a,
    0x24, 0x34, 0x00, 0x27, 0x37, 0x00, 0x28, 0x38, 0x00, 0x2b, 0x3b, 0x00,
    0x2c, 0x3c, 0x00, 0x33, 0x40, 0x01, 0x34, 0x80, 0x01, 0x35, 0xc0, 0x01,
    0x37, 0x35, 0x00, 0x38, 0x36, 0x00, 0x52, 0x32, 0x00, 0x53, 0x33, 0x00,
    0x54, 0x2c, 0x00, 0x55, 0x2d, 0x00, 0x56, 0x2e, 0x00, 0x57, 0x2f, 0x00,
    0x58, 0x39, 0x00, 0x59, 0x3a, 0x00, 0x5a, 0x3d, 0x00, 0x5b, 0x00, 0x01,
    0x64, 0x30, 0x00, 0x65, 0x31, 0x00, 0x66, 0x3e, 0x00, 0x67, 0x3f, 0x00,
    0x68, 0x1e, 0x00, 0x69, 0x1f, 0x00, 0x6a, 0x20, 0x00, 0x6b, 0x21, 0x00,
    0x6c, 0x28, 0x00, 0x6d, 0x29, 0x00, 0xc8, 0x80, 0x00, 0xc9, 0xc0, 0x00,
    0xca, 0x1a, 0x00, 0xcb, 0x1b, 0x00, 0xcc, 0x1c, 0x00, 0xcd, 0x1d, 0x00,
    0xd2, 0x22, 0x00, 0xd3, 0x23, 0x00, 0xd4, 0x24, 0x00, 0xd5, 0x25, 0x00,
    0xd6, 0x26, 0x00, 0xd7, 0x27, 0x00, 0xda, 0x2a, 0x00, 0xdb, 0x2b, 0x00,
    0x14, 0x4a, 0x80, 0x02, 0x4b, 0xc0, 0x02, 0x4c, 0x00, 0x03, 0x4d, 0x40,
    0x03, 0x52, 0x00, 0x05, 0x53, 0x40, 0x05, 0x54, 0x80, 0x05, 0x55, 0xc0,
    0x05, 0x5a, 0x00, 0x06, 0x5b, 0x40, 0x06, 0x64, 0x80, 0x06, 0x65, 0xc0,
    0x06, 0x6c, 0x00, 0x02, 0x6d, 0x40, 0x02, 0x72, 0x80, 0x03, 0x73, 0xc0,
    0x03, 0x74, 0x00, 0x04, 0x75, 0x40, 0x04, 0x76, 0x80, 0x04, 0x77, 0xc0,
    0x04, 0xff,
];

/// `kFaxWhiteRunIns`
#[rustfmt::skip]
const FAX_WHITE_RUN_INS: [u8; 325] = [
    0x00, 0x00, 0x00, 0x06, 0x07, 0x02, 0x00, 0x08, 0x03, 0x00, 0x0b, 0x04,
    0x00, 0x0c, 0x05, 0x00, 0x0e, 0x06, 0x00, 0x0f, 0x07, 0x00, 0x06, 0x07,
    0x0a, 0x00, 0x08, 0x0b, 0x00, 0x12, 0x80, 0x00, 0x13, 0x08, 0x00, 0x14,
    0x09, 0x00, 0x1b, 0x40, 0x00, 0x09, 0x03, 0x0d, 0x00, 0x07, 0x01, 0x00,
    0x08, 0x0c, 0x00, 0x17, 0xc0, 0x00, 0x18, 0x80, 0x06, 0x2a, 0x10, 0x00,
    0x2b, 0x11, 0x00, 0x34, 0x0e, 0x00, 0x35, 0x0f, 0x00, 0x0c, 0x03, 0x16,
    0x00, 0x04, 0x17, 0x00, 0x08, 0x14, 0x00, 0x0c, 0x13, 0x00, 0x13, 0x1a,
    0x00, 0x17, 0x15, 0x00, 0x18, 0x1c, 0x00, 0x24, 0x1b, 0x00, 0x27, 0x12,
    0x00, 0x28, 0x18, 0x00, 0x2b, 0x19, 0x00, 0x37, 0x00, 0x01, 0x2a, 0x02,
    0x1d, 0x00, 0x03, 0x1e, 0x00, 0x04, 0x2d, 0x00, 0x05, 0x2e, 0x00, 0x0a,
    0x2f, 0x00, 0x0b, 0x30, 0x00, 0x12, 0x21, 0x00, 0x13, 0x22, 0x00, 0x14,
    0x23, 0x00, 0x15, 0x24, 0x00, 0x16, 0x25, 0x00, 0x17, 0x26, 0x00, 0x1a,
    0x1f, 0x00, 0x1b, 0x20, 0x00, 0x24, 0x35, 0x00, 0x25, 0x36, 0x00, 0x28,
    0x27, 0x00, 0x29, 0x28, 0x00, 0x2a, 0x29, 0x00, 0x2b, 0x2a, 0x00, 0x2c,
    0x2b, 0x00, 0x2d, 0x2c, 0x00, 0x32, 0x3d, 0x00, 0x33, 0x3e, 0x00, 0x34,
    0x3f, 0x00, 0x35, 0x00, 0x00, 0x36, 0x40, 0x01, 0x37, 0x80, 0x01, 0x4a,
    0x3b, 0x00, 0x4b, 0x3c, 0x00, 0x52, 0x31, 0x00, 0x53, 0x32, 0x00, 0x54,
    0x33, 0x00, 0x55, 0x34, 0x00, 0x58, 0x37, 0x00, 0x59, 0x38, 0x00, 0x5a,
    0x39, 0x00, 0x5b, 0x3a, 0x00, 0x64, 0xc0, 0x01, 0x65, 0x00, 0x02, 0x67,
    0x80, 0x02, 0x68, 0x40, 0x02, 0x10, 0x98, 0xc0, 0x05, 0x99, 0x00, 0x06,
    0x9a, 0x40, 0x06, 0x9b, 0xc0, 0x06, 0xcc, 0xc0, 0x02, 0xcd, 0x00, 0x03,
    0xd2, 0x40, 0x03, 0xd3, 0x80, 0x03, 0xd4, 0xc0, 0x03, 0xd5, 0x00, 0x04,
    0xd6, 0x40, 0x04, 0xd7, 0x80, 0x04, 0xd8, 0xc0, 0x04, 0xd9, 0x00, 0x05,
    0xda, 0x40, 0x05, 0xdb, 0x80, 0x05, 0x00, 0x03, 0x08, 0x00, 0x07, 0x0c,
    0x40, 0x07, 0x0d, 0x80, 0x07, 0x0a, 0x12, 0xc0, 0x07, 0x13, 0x00, 0x08,
    0x14, 0x40, 0x08, 0x15, 0x80, 0x08, 0x16, 0xc0, 0x08, 0x17, 0x00, 0x09,
    0x1c, 0x40, 0x09, 0x1d, 0x80, 0x09, 0x1e, 0xc0, 0x09, 0x1f, 0x00, 0x0a,
    0xff,
];

/// `GetSrcBitSize`
fn get_src_bit_size(src_buf: &[u8]) -> u32 {
    // The C++ `checked_cast`s, and aborts on 512 MiB of data.
    u32::try_from(src_buf.len().saturating_mul(8)).unwrap_or(u32::MAX)
}

/// `FaxGetRun`: reads one run length code from the table `ins_array`.
fn fax_get_run(ins_array: &[u8], src_buf: &[u8], bitpos: &mut u32) -> Option<u16> {
    let bitsize = get_src_bit_size(src_buf);
    let mut code: u32 = 0;
    let mut ins_off = 0usize;
    loop {
        let ins = ins_array[ins_off];
        ins_off += 1;
        if ins == 0xff {
            return None;
        }

        if *bitpos >= bitsize {
            return None;
        }

        code <<= 1;
        if next_bit(src_buf, bitpos) {
            code += 1;
        }
        let next_off = ins_off + usize::from(ins) * 3;
        while ins_off < next_off {
            if u32::from(ins_array[ins_off]) == code {
                return Some(
                    u16::from(ins_array[ins_off + 1]) + u16::from(ins_array[ins_off + 2]) * 256,
                );
            }
            ins_off += 3;
        }
    }
}

/// Why a run could not be read.
enum RunError {
    /// The bits are not a code of the table, or the data ended.
    BadCode,
    /// The run is longer than the row.
    TooLong,
}

/// A whole run: make-up codes until a terminating code (below 64).
///
/// This is the loop `FaxG4GetRow` has twice and `FaxGet1DLine` once.
fn fax_get_whole_run(
    white: bool,
    src_buf: &[u8],
    bitpos: &mut u32,
    columns: i32,
) -> Result<i32, RunError> {
    let ins_array: &[u8] = if white {
        &FAX_WHITE_RUN_INS
    } else {
        &FAX_BLACK_RUN_INS
    };
    let mut run_len: i32 = 0;
    loop {
        let Some(run) = fax_get_run(ins_array, src_buf, bitpos) else {
            return Err(RunError::BadCode);
        };
        // Since `run` is 16-bit, it cannot cause `run_len` to overflow
        // with the `columns` check below.
        run_len += i32::from(run);
        if run_len > columns {
            // No legal 1-D run exceeds the row width, which is bound by
            // `kFaxMaxImageDimension`.
            return Err(RunError::TooLong);
        }

        if run < 64 {
            return Ok(run_len);
        }
    }
}

/// `FaxG4GetRow`: decodes one two-dimensionally coded row. `dest_buf` is all
/// white on entry, `ref_buf` is the row above.
fn fax_g4_get_row(
    src_buf: &[u8],
    bitpos: &mut u32,
    dest_buf: &mut [u8],
    ref_buf: &[u8],
    columns: i32,
) {
    // See TABLE 1/T.6 "Code table" in ITU-T T.6.
    let mut a0: i32 = -1;
    let mut a0color = true;

    let bitsize = get_src_bit_size(src_buf);
    loop {
        if *bitpos >= bitsize {
            return;
        }

        let a1: i32;
        let a2: i32;

        let mut v_delta = 0;
        if !next_bit(src_buf, bitpos) {
            if *bitpos >= bitsize {
                return;
            }

            let bit1 = next_bit(src_buf, bitpos);
            if *bitpos >= bitsize {
                return;
            }

            let bit2 = next_bit(src_buf, bitpos);
            if bit1 {
                // Mode "Vertical", VR(1), VL(1).
                v_delta = if bit2 { 1 } else { -1 };
            } else if bit2 {
                // Mode "Horizontal".
                let Ok(mut run_len1) = fax_get_whole_run(a0color, src_buf, bitpos, columns) else {
                    return;
                };
                if a0 < 0 {
                    run_len1 += 1;
                }

                let Some(safe_a1) = a0.checked_add(run_len1) else {
                    return;
                };

                a1 = safe_a1;
                if !a0color {
                    fax_fill_bits(dest_buf, columns, a0, a1);
                }

                let Ok(run_len2) = fax_get_whole_run(!a0color, src_buf, bitpos, columns) else {
                    return;
                };

                let Some(safe_a2) = a1.checked_add(run_len2) else {
                    return;
                };

                a2 = safe_a2;
                if a0color {
                    fax_fill_bits(dest_buf, columns, a1, a2);
                }

                a0 = a2;
                if a0 < columns {
                    continue;
                }

                return;
            } else {
                if *bitpos >= bitsize {
                    return;
                }

                if next_bit(src_buf, bitpos) {
                    let (_b1, b2) = fax_g4_find_b1_b2(ref_buf, columns, a0, a0color);

                    // Mode "Pass".
                    if !a0color {
                        fax_fill_bits(dest_buf, columns, a0, b2);
                    }

                    if b2 >= columns {
                        return;
                    }

                    a0 = b2;
                    continue;
                }

                if *bitpos >= bitsize {
                    return;
                }

                let next_bit1 = next_bit(src_buf, bitpos);
                if *bitpos >= bitsize {
                    return;
                }

                let next_bit2 = next_bit(src_buf, bitpos);
                if next_bit1 {
                    // Mode "Vertical", VR(2), VL(2).
                    v_delta = if next_bit2 { 2 } else { -2 };
                } else if next_bit2 {
                    if *bitpos >= bitsize {
                        return;
                    }

                    // Mode "Vertical", VR(3), VL(3).
                    v_delta = if next_bit(src_buf, bitpos) { 3 } else { -3 };
                } else {
                    if *bitpos >= bitsize {
                        return;
                    }

                    // Extension
                    if next_bit(src_buf, bitpos) {
                        *bitpos = bitpos.wrapping_add(3);
                        continue;
                    }
                    *bitpos = bitpos.wrapping_add(5);
                    return;
                }
            }
        } else {
            // Mode "Vertical", V(0).
        }

        let (b1, _b2) = fax_g4_find_b1_b2(ref_buf, columns, a0, a0color);

        let Some(safe_a1) = b1.checked_add(v_delta) else {
            return;
        };

        a1 = safe_a1;
        if !a0color {
            fax_fill_bits(dest_buf, columns, a0, a1);
        }

        if a1 >= columns {
            return;
        }

        // The position of picture element must be monotonic increasing.
        if a0 >= a1 {
            return;
        }

        a0 = a1;
        a0color = !a0color;
    }
}

/// `FaxSkipEOL`: skips an end-of-line code (eleven or more zero bits and a
/// one) if the data is at one, and otherwise leaves the position alone.
fn fax_skip_eol(src_buf: &[u8], bitpos: &mut u32) {
    let bitsize = get_src_bit_size(src_buf);
    let startbit = *bitpos;
    while *bitpos < bitsize {
        if !next_bit(src_buf, bitpos) {
            continue;
        }
        if *bitpos - startbit <= 11 {
            *bitpos = startbit;
        }
        return;
    }
}

/// `FaxGet1DLine`: decodes one one-dimensionally coded row.
fn fax_get_1d_line(src_buf: &[u8], bitpos: &mut u32, dest_buf: &mut [u8], columns: i32) {
    let bitsize = get_src_bit_size(src_buf);
    let mut color = true;
    let mut startpos: i32 = 0;
    loop {
        if *bitpos >= bitsize {
            return;
        }

        let run_len = match fax_get_whole_run(color, src_buf, bitpos, columns) {
            Ok(run_len) => run_len,
            Err(RunError::BadCode) => {
                // Go on to after the next one bit.
                while *bitpos < bitsize {
                    if next_bit(src_buf, bitpos) {
                        return;
                    }
                }
                return;
            }
            Err(RunError::TooLong) => return,
        };
        if !color {
            fax_fill_bits(dest_buf, columns, startpos, startpos + run_len);
        }

        startpos += run_len;
        if startpos >= columns {
            break;
        }

        color = !color;
    }
}

/// `FaxDecoder`
struct FaxDecoder<S> {
    base: ScanlineDecoderBase,
    encoding: i32,
    bitpos: u32,
    /// Set to `orig_encoded_byte_align` in `rewind` before it gets read.
    byte_align: bool,
    orig_encoded_byte_align: bool,
    end_of_line: bool,
    black: bool,
    src_span: S,
    scanline_buf: Vec<u8>,
    ref_buf: Vec<u8>,
}

impl<S: AsRef<[u8]>> FaxDecoder<S> {
    /// `FaxDecoder::FaxDecoder`
    fn new(
        src_span: S,
        width: i32,
        height: i32,
        k: i32,
        end_of_line: bool,
        encoded_byte_align: bool,
        black_is_1: bool,
    ) -> Option<Self> {
        let pitch = calculate_pitch32(FAX_BPC, width)?;
        Some(Self {
            base: ScanlineDecoderBase::new(width, height, width, height, FAX_COMPS, FAX_BPC, pitch),
            encoding: k,
            bitpos: 0,
            byte_align: false,
            orig_encoded_byte_align: encoded_byte_align,
            end_of_line,
            black: black_is_1,
            src_span,
            scanline_buf: vec![0; pitch as usize],
            ref_buf: vec![0; pitch as usize],
        })
    }

    /// `FaxDecoder::InvertBuffer`
    fn invert_buffer(&mut self) {
        for byte in &mut self.scanline_buf {
            *byte = !*byte;
        }
    }
}

impl<S: AsRef<[u8]>> ScanlineDecoder for FaxDecoder<S> {
    fn base(&self) -> &ScanlineDecoderBase {
        &self.base
    }

    fn base_mut(&mut self) -> &mut ScanlineDecoderBase {
        &mut self.base
    }

    /// `FaxDecoder::Rewind`
    fn rewind(&mut self) -> bool {
        self.ref_buf.fill(0xff);
        self.bitpos = 0;
        self.byte_align = self.orig_encoded_byte_align;
        true
    }

    /// `FaxDecoder::GetNextLine`
    fn get_next_line(&mut self) -> bool {
        let src_span = self.src_span.as_ref();
        let orig_width = self.base.orig_width;
        let bitsize = get_src_bit_size(src_span);
        fax_skip_eol(src_span, &mut self.bitpos);
        if self.bitpos >= bitsize {
            return false;
        }

        self.scanline_buf.fill(0xff);
        if self.encoding < 0 {
            fax_g4_get_row(
                src_span,
                &mut self.bitpos,
                &mut self.scanline_buf,
                &self.ref_buf,
                orig_width,
            );
            self.ref_buf.copy_from_slice(&self.scanline_buf);
        } else if self.encoding == 0 {
            fax_get_1d_line(
                src_span,
                &mut self.bitpos,
                &mut self.scanline_buf,
                orig_width,
            );
        } else {
            if next_bit(src_span, &mut self.bitpos) {
                fax_get_1d_line(
                    src_span,
                    &mut self.bitpos,
                    &mut self.scanline_buf,
                    orig_width,
                );
            } else {
                fax_g4_get_row(
                    src_span,
                    &mut self.bitpos,
                    &mut self.scanline_buf,
                    &self.ref_buf,
                    orig_width,
                );
            }
            self.ref_buf.copy_from_slice(&self.scanline_buf);
        }
        if self.end_of_line {
            fax_skip_eol(src_span, &mut self.bitpos);
        }

        if self.byte_align && self.bitpos < bitsize {
            let mut bitpos0 = self.bitpos;
            // `FxAlignToBoundary<8>`
            let bitpos1 = self.bitpos.wrapping_add(7) & !7;
            while self.byte_align && bitpos0 < bitpos1 {
                let bit = src_span
                    .get((bitpos0 / 8) as usize)
                    .is_some_and(|byte| byte & (1 << (7 - bitpos0 % 8)) != 0);
                if bit {
                    self.byte_align = false;
                } else {
                    bitpos0 += 1;
                }
            }
            if self.byte_align {
                self.bitpos = bitpos1;
            }
        }
        if self.black {
            self.invert_buffer();
        }
        true
    }

    fn line(&self) -> &[u8] {
        &self.scanline_buf
    }

    /// `FaxDecoder::GetSrcOffset`
    fn get_src_offset(&mut self) -> u32 {
        let src_len = self.src_span.as_ref().len();
        (self.bitpos.div_ceil(8) as usize).min(src_len) as u32
    }
}

/// `FaxModule::CreateDecoder`: a row decoder for a CCITT fax image.
///
/// `width` and `height` are the image's; `columns` and `rows`, the filter's
/// `/Columns` and `/Rows`, take their place where they are not 0. `k`,
/// `end_of_line`, `encoded_byte_align` and `black_is_1` are the filter's
/// `/K`, `/EndOfLine`, `/EncodedByteAlign` and `/BlackIs1`: a negative `k` is
/// Group 4, 0 is Group 3 one-dimensional, a positive `k` is Group 3 with both
/// kinds of row.
///
/// `src_span` may own the data or borrow it. `None` for a size that is not
/// positive or is more than 65535.
#[allow(clippy::too_many_arguments)]
pub fn create_decoder<'a, S: AsRef<[u8]> + 'a>(
    src_span: S,
    width: i32,
    height: i32,
    k: i32,
    end_of_line: bool,
    encoded_byte_align: bool,
    black_is_1: bool,
    columns: i32,
    rows: i32,
) -> Option<Box<dyn ScanlineDecoder + 'a>> {
    let actual_width = if columns != 0 { columns } else { width };
    let actual_height = if rows != 0 { rows } else { height };

    // Reject invalid values.
    if actual_width <= 0 || actual_height <= 0 {
        return None;
    }

    // Reject unreasonable large input.
    if actual_width > FAX_MAX_IMAGE_DIMENSION || actual_height > FAX_MAX_IMAGE_DIMENSION {
        return None;
    }

    Some(Box::new(FaxDecoder::new(
        src_span,
        actual_width,
        actual_height,
        k,
        end_of_line,
        encoded_byte_align,
        black_is_1,
    )?))
}

/// `FaxModule::FaxG4Decode`: decodes `height` Group 4 rows of `width` pixels
/// from `src`, starting at the bit `starting_bitpos`, into `dest`, each row
/// taking `pitch` bytes. Returns the bit position after the last row.
///
/// `dest` must hold `height * pitch` bytes. The C++ takes the bit position as
/// `uint32_t` and `CHECK`s that `pitch` is positive and `dest` large enough;
/// here a `pitch` that is not positive decodes nothing, and rows that do not
/// fit in `dest` are not decoded.
pub fn fax_g4_decode(
    src: &[u8],
    starting_bitpos: i32,
    width: i32,
    height: i32,
    pitch: i32,
    dest: &mut [u8],
) -> i32 {
    let pitch = match usize::try_from(pitch) {
        Ok(pitch) if pitch > 0 => pitch,
        _ => return starting_bitpos,
    };

    let mut ref_buf = vec![0xffu8; pitch];
    let mut bitpos = starting_bitpos as u32;
    let mut dest_buf = dest;
    for _ in 0..height {
        if dest_buf.len() < pitch {
            break;
        }
        let (line_span, rest) = std::mem::take(&mut dest_buf).split_at_mut(pitch);
        dest_buf = rest;
        line_span.fill(0xff);
        fax_g4_get_row(src, &mut bitpos, line_span, &ref_buf, width);
        ref_buf.copy_from_slice(line_span);
    }
    bitpos as i32
}

#[cfg(test)]
mod tests;
