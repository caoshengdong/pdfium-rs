// Copyright 2026 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxcodec/fax/faxmodule_unittest.cpp

use super::*;

// Real-world 44x46 1-D CCITT Group 3 encoded fax stream (containing 38 rows).
const FAX_1D_DATA: [u8; 88] = [
    0x26, 0xa0, 0x86, 0x80, 0xde, 0x08, 0x1e, 0x11, 0xe1, 0x87, 0x84, 0x08, 0x30, 0xf4, 0x13, 0x7a,
    0x4d, 0xf0, 0xef, 0x4d, 0xbe, 0xdb, 0xff, 0xff, 0x6f, 0xfd, 0xaf, 0x0c, 0x2f, 0x1f, 0xff, 0x21,
    0xb3, 0x4c, 0x82, 0xe3, 0x30, 0x44, 0xe7, 0xc1, 0x1a, 0x09, 0xc2, 0x05, 0xe1, 0x05, 0xe9, 0x7a,
    0x5e, 0x97, 0xa5, 0xff, 0xa5, 0xfe, 0x0a, 0x3f, 0x5f, 0xfa, 0xff, 0xfb, 0x5c, 0x9a, 0xaa, 0x30,
    0xbe, 0xd2, 0x7a, 0xdb, 0x4a, 0xd7, 0x0d, 0xa4, 0xda, 0x5b, 0x61, 0x28, 0xf0, 0xc4, 0x26, 0xb2,
    0x16, 0x81, 0x85, 0x00, 0x10, 0x01, 0x00, 0x0a,
];

// Real-world 548x238 2-D CCITT Group 4 encoded fax stream (containing
// 177 rows).
const FAX_G4_DATA: [u8; 94] = [
    0x2e, 0x5e, 0x46, 0xc0, 0xd2, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xc2, 0x20, 0x6c, 0x5e,
    0x45, 0xc4, 0x5e, 0x3f, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfc, 0x5e, 0x40, 0x40, 0x5e, 0x44,
];

const EMPTY: &[u8] = &[];

#[test]
fn bad_dimensions() {
    // Reject non-positive dimensions.
    assert!(create_decoder(EMPTY, 0, 10, 0, false, false, false, 0, 0).is_none());
    assert!(create_decoder(EMPTY, 10, 0, 0, false, false, false, 0, 0).is_none());
    assert!(create_decoder(EMPTY, -1, 10, 0, false, false, false, 0, 0).is_none());
    assert!(create_decoder(EMPTY, 10, -1, 0, false, false, false, 0, 0).is_none());

    // Reject dimensions exceeding `kFaxMaxImageDimension`.
    assert!(create_decoder(EMPTY, 65536, 10, 0, false, false, false, 0, 0).is_none());
    assert!(create_decoder(EMPTY, 10, 65536, 0, false, false, false, 0, 0).is_none());

    // Reject invalid Columns and Rows overrides.
    assert!(create_decoder(EMPTY, 10, 10, 0, false, false, false, -1, 10).is_none());
    assert!(create_decoder(EMPTY, 10, 10, 0, false, false, false, 65536, 10).is_none());
    assert!(create_decoder(EMPTY, 10, 10, 0, false, false, false, 10, -1).is_none());
    assert!(create_decoder(EMPTY, 10, 10, 0, false, false, false, 10, 65536).is_none());
}

#[test]
fn empty_input() {
    let mut decoder = create_decoder(EMPTY, 10, 10, 0, false, false, false, 0, 0).unwrap();
    assert_eq!(10, decoder.get_width());
    assert_eq!(10, decoder.get_height());
    assert!(decoder.get_scanline(0).is_empty());
    assert_eq!(0, decoder.get_src_offset());
}

#[test]
fn group3_1d_decode() {
    let mut decoder =
        create_decoder(&FAX_1D_DATA[..], 44, 46, 0, false, false, false, 44, 46).unwrap();
    assert_eq!(44, decoder.get_width());
    assert_eq!(46, decoder.get_height());

    // Data has 38 rows.
    for i in 0..38 {
        let line = decoder.get_scanline(i);
        assert!(!line.is_empty(), "Failed at line {i}");
        assert!(line.len() >= 6);
    }

    // Subsequent rows past the end of stream data should be empty.
    assert!(decoder.get_scanline(38).is_empty());

    assert!(decoder.get_src_offset() > 0);

    // Rewinding to line 0 should succeed and produce line 0 again.
    let line0 = decoder.get_scanline(0);
    assert!(!line0.is_empty());
}

#[test]
fn group3_1d_black_is_1() {
    let mut normal_decoder =
        create_decoder(&FAX_1D_DATA[..], 44, 46, 0, false, false, false, 44, 46).unwrap();
    let mut black1_decoder =
        create_decoder(&FAX_1D_DATA[..], 44, 46, 0, false, false, true, 44, 46).unwrap();

    for i in 0..38 {
        let normal_line = normal_decoder.get_scanline(i);
        let black1_line = black1_decoder.get_scanline(i);
        assert!(!normal_line.is_empty(), "Line {i}");
        assert_eq!(normal_line.len(), black1_line.len(), "Line {i}");
        for j in 0..normal_line.len() {
            assert_eq!(
                normal_line[j], !black1_line[j],
                "Mismatch at line {i} byte {j}"
            );
        }
    }
}

#[test]
fn group4_decode() {
    let mut decoder = create_decoder(
        &FAX_G4_DATA[..],
        548,
        238,
        -1,
        false,
        false,
        false,
        548,
        238,
    )
    .unwrap();
    assert_eq!(548, decoder.get_width());
    assert_eq!(238, decoder.get_height());

    // Data has 177 rows.
    for i in 0..177 {
        let line = decoder.get_scanline(i);
        assert!(!line.is_empty(), "Failed at line {i}");
        assert!(line.len() >= 69);
    }

    // Subsequent rows past the end of stream data should be empty.
    assert!(decoder.get_scanline(177).is_empty());

    assert!(decoder.get_src_offset() > 0);
}

#[test]
fn group4_fax_g4_decode() {
    const WIDTH: i32 = 548;
    const HEIGHT: i32 = 238;
    const PITCH: i32 = (WIDTH + 7) / 8;
    let mut dest_buf = vec![0u8; (PITCH * HEIGHT) as usize];

    let end_bitpos = fax_g4_decode(&FAX_G4_DATA, 0, WIDTH, HEIGHT, PITCH, &mut dest_buf);
    assert!(end_bitpos > 0);
    assert!(end_bitpos as usize <= FAX_G4_DATA.len() * 8);
}

#[test]
fn encoded_byte_align_rewind() {
    // 4x2 1-D CCITT Group 3 stream with `EncodedByteAlign` enabled:
    // - Byte 0 (0xb0 = 1011_0000): 4-bit white run of 4 (1011), padded with four
    //   zero bits to align to the next byte boundary.
    // - Byte 1 (0x7f = 0111_11_11): 4-bit white run of 2 (0111) + 2-bit black run
    //   of 2 (11), followed by non-zero trailing bits (11) that clear
    //   `byte_align_`.
    const INPUT: [u8; 2] = [0xb0, 0x7f];
    const EXPECTED_ROW0: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
    const EXPECTED_ROW1: [u8; 4] = [0xcf, 0xff, 0xff, 0xff];

    let mut decoder = create_decoder(&INPUT[..], 4, 2, 0, false, true, false, 4, 2).unwrap();

    assert_eq!(decoder.get_scanline(0), EXPECTED_ROW0);
    assert_eq!(decoder.get_scanline(1), EXPECTED_ROW1);

    // Reading scanline 0 again rewinds the decoder.
    assert_eq!(decoder.get_scanline(0), EXPECTED_ROW0);
    assert_eq!(decoder.get_scanline(1), EXPECTED_ROW1);
}

// The tests from here on are not in PDFium.

/// Reads a run length table back into (code length, code, run) entries.
fn read_table(ins_array: &[u8]) -> Vec<(u32, u32, u32)> {
    let mut entries = Vec::new();
    let mut offset = 0;
    let mut length = 0;
    loop {
        let count = ins_array[offset];
        offset += 1;
        if count == 0xff {
            break;
        }
        length += 1;
        for _ in 0..count {
            let code = u32::from(ins_array[offset]);
            let run = u32::from(ins_array[offset + 1]) + u32::from(ins_array[offset + 2]) * 256;
            entries.push((length, code, run));
            offset += 3;
        }
    }
    assert_eq!(offset, ins_array.len());
    entries
}

#[test]
fn run_tables() {
    for (table, shortest, longest) in [
        (&FAX_WHITE_RUN_INS[..], 4, 12),
        (&FAX_BLACK_RUN_INS[..], 2, 13),
    ] {
        let entries = read_table(table);
        // Terminating codes 0 to 63, make-up codes 64 to 2560 in steps of 64:
        // each once.
        let mut runs: Vec<u32> = entries.iter().map(|entry| entry.2).collect();
        runs.sort_unstable();
        let expected: Vec<u32> = (0..64).chain((1..=40).map(|i| i * 64)).collect();
        assert_eq!(runs, expected);
        assert_eq!(entries.iter().map(|entry| entry.0).min(), Some(shortest));
        assert_eq!(entries.iter().map(|entry| entry.0).max(), Some(longest));
        // A prefix code: no code is the start of another.
        for (i, a) in entries.iter().enumerate() {
            assert!(a.1 < (1 << a.0));
            for b in &entries[i + 1..] {
                let (short, long) = if a.0 <= b.0 { (a, b) } else { (b, a) };
                assert!(long.1 >> (long.0 - short.0) != short.1, "{a:?} and {b:?}");
            }
        }
    }
    // A few codes of ITU-T T.4, tables 2 and 3.
    let white = read_table(&FAX_WHITE_RUN_INS);
    assert!(white.contains(&(8, 0b0011_0101, 0)));
    assert!(white.contains(&(6, 0b00_0111, 1)));
    assert!(white.contains(&(4, 0b1011, 4)));
    assert!(white.contains(&(8, 0b0011_0100, 63)));
    assert!(white.contains(&(5, 0b1_1011, 64)));
    assert!(white.contains(&(9, 0b0_1001_1011, 1728)));
    assert!(white.contains(&(12, 0b0000_0001_1111, 2560)));
    let black = read_table(&FAX_BLACK_RUN_INS);
    assert!(black.contains(&(10, 0b00_0011_0111, 0)));
    assert!(black.contains(&(3, 0b010, 1)));
    assert!(black.contains(&(2, 0b11, 2)));
    assert!(black.contains(&(12, 0b0000_0110_0111, 63)));
    assert!(black.contains(&(10, 0b00_0000_1111, 64)));
    assert!(black.contains(&(13, 0b0_0000_0110_0101, 1728)));
    assert!(black.contains(&(12, 0b0000_0001_1111, 2560)));
}

/// A bit writer, most significant bit first.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    count: usize,
}

impl Bits {
    fn put(&mut self, code: u32, length: u32) {
        for i in (0..length).rev() {
            if self.count.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if (code >> i) & 1 != 0 {
                *self.bytes.last_mut().unwrap() |= 1 << (7 - self.count % 8);
            }
            self.count += 1;
        }
    }

    fn put_run(&mut self, white: bool, mut run: u32) {
        let table = read_table(if white {
            &FAX_WHITE_RUN_INS
        } else {
            &FAX_BLACK_RUN_INS
        });
        let find = |run: u32| *table.iter().find(|entry| entry.2 == run).unwrap();
        while run >= 64 {
            let makeup = (run / 64).min(40) * 64;
            let (length, code, _) = find(makeup);
            self.put(code, length);
            run -= makeup;
        }
        let (length, code, _) = find(run);
        self.put(code, length);
    }

    fn align(&mut self) {
        self.count = self.bytes.len() * 8;
    }
}

/// The runs of a row of `width` pixels: white first, alternating.
fn runs_of(row: &[u8], width: usize) -> Vec<u32> {
    let mut runs = Vec::new();
    let mut white = true;
    let mut run = 0;
    for x in 0..width {
        let is_white = row[x / 8] & (1 << (7 - x % 8)) != 0;
        if is_white != white {
            runs.push(run);
            run = 0;
            white = is_white;
        }
        run += 1;
    }
    runs.push(run);
    runs
}

/// Encodes a row one-dimensionally (ITU-T T.4, 4.1).
fn encode_1d(bits: &mut Bits, row: &[u8], width: usize) {
    let mut white = true;
    for run in runs_of(row, width) {
        bits.put_run(white, run);
        white = !white;
    }
}

/// The position of the next changing element after `pos` on `row`, or
/// `width`. `pos` -1 is the imaginary white element before the row.
fn next_change(row: &[u8], width: i32, pos: i32) -> i32 {
    let color = |x: i32| x < 0 || row[(x / 8) as usize] & (1 << (7 - x % 8)) != 0;
    let start = color(pos);
    let mut x = pos + 1;
    while x < width && color(x) == start {
        x += 1;
    }
    x
}

/// Encodes a row two-dimensionally (ITU-T T.6, 2.2) against `reference`.
fn encode_2d(bits: &mut Bits, row: &[u8], reference: &[u8], width: i32) {
    let color = |line: &[u8], x: i32| x < 0 || line[(x / 8) as usize] & (1 << (7 - x % 8)) != 0;
    let mut a0 = -1;
    let mut a0_white = true;
    while a0 < width {
        let a1 = next_change(row, width, a0);
        let a2 = if a1 < width {
            next_change(row, width, a1)
        } else {
            width
        };
        // b1: the first changing element on the reference line to the right
        // of a0 and of opposite colour to a0.
        let mut b1 = next_change(reference, width, a0);
        if b1 < width && color(reference, b1) == a0_white {
            b1 = next_change(reference, width, b1);
        }
        let b2 = if b1 < width {
            next_change(reference, width, b1)
        } else {
            width
        };
        if b2 < a1 {
            // Pass mode.
            bits.put(0b0001, 4);
            a0 = b2;
        } else if (a1 - b1).abs() <= 3 {
            // Vertical mode.
            match a1 - b1 {
                0 => bits.put(0b1, 1),
                1 => bits.put(0b011, 3),
                2 => bits.put(0b00_0011, 6),
                3 => bits.put(0b000_0011, 7),
                -1 => bits.put(0b010, 3),
                -2 => bits.put(0b00_0010, 6),
                _ => bits.put(0b000_0010, 7),
            }
            a0 = a1;
            a0_white = !a0_white;
        } else {
            // Horizontal mode.
            bits.put(0b001, 3);
            let first = if a0 < 0 { a1 } else { a1 - a0 };
            bits.put_run(a0_white, first as u32);
            bits.put_run(!a0_white, (a2 - a1) as u32);
            a0 = a2;
        }
    }
}

/// A test image: `height` rows of `width` pixels in a pitch of whole 32-bit
/// words, with long and short runs, rows like the one above and rows that
/// are not.
fn test_image(width: usize, height: usize) -> Vec<Vec<u8>> {
    let pitch = width.div_ceil(32) * 4;
    let mut state = 4242u32;
    let mut next = move || {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
        state >> 16
    };
    let mut rows: Vec<Vec<u8>> = Vec::new();
    for y in 0..height {
        let mut row = vec![0xffu8; pitch];
        match y % 6 {
            // All white.
            0 => {}
            // The row above, some runs moved a little.
            1 | 2 if y > 0 => {
                let above = &rows[y - 1];
                let mut x = 0;
                let mut white = true;
                for run in runs_of(above, width) {
                    let shift = (next() % 5) as i32 - 2;
                    let end = ((x + run as i32 + shift).max(x)).min(width as i32);
                    if !white {
                        for bit in x..end {
                            row[(bit / 8) as usize] &= !(1 << (7 - bit % 8));
                        }
                    }
                    x = end;
                    white = !white;
                }
            }
            // Random runs, some long.
            _ => {
                let mut x = 0usize;
                let mut white = next() % 2 == 0;
                while x < width {
                    let run = match next() % 4 {
                        0 => next() % 3 + 1,
                        1 => next() % 70,
                        2 => next() % 700,
                        _ => next() % 20,
                    } as usize;
                    let end = (x + run).min(width);
                    if !white {
                        for bit in x..end {
                            row[bit / 8] &= !(1 << (7 - bit % 8));
                        }
                    }
                    x = end;
                    white = !white;
                }
            }
        }
        // Bits past the width stay white, as the decoder leaves them.
        rows.push(row);
    }
    rows
}

fn check_rows(decoder: &mut dyn ScanlineDecoder, rows: &[Vec<u8>]) {
    for (y, row) in rows.iter().enumerate() {
        assert_eq!(decoder.get_scanline(y as i32), &row[..], "row {y}");
    }
}

#[test]
fn group4_round_trip() {
    for width in [1usize, 7, 8, 31, 32, 33, 200, 1728, 2600, 5000] {
        let rows = test_image(width, 60);
        let mut bits = Bits::default();
        let white = vec![0xffu8; rows[0].len()];
        for (y, row) in rows.iter().enumerate() {
            let reference = if y == 0 { &white } else { &rows[y - 1] };
            encode_2d(&mut bits, row, reference, width as i32);
        }
        // End of facsimile block.
        bits.put(1, 12);
        bits.put(1, 12);
        let coded_bits = bits.count - 24;
        let src = bits.bytes;

        let mut decoder =
            create_decoder(&src[..], width as i32, 60, -1, false, false, false, 0, 0).unwrap();
        assert_eq!(decoder.get_pitch() as usize, rows[0].len());
        check_rows(decoder.as_mut(), &rows);
        // And again from the top.
        check_rows(decoder.as_mut(), &rows[..3]);

        // The same through `fax_g4_decode`, with the pitch JBIG2 uses.
        let pitch = width.div_ceil(8);
        let mut dest = vec![0u8; pitch * 60];
        let end = fax_g4_decode(&src, 0, width as i32, 60, pitch as i32, &mut dest);
        assert_eq!(end as usize, coded_bits, "width {width}");
        for (y, row) in rows.iter().enumerate() {
            assert_eq!(
                dest[y * pitch..(y + 1) * pitch],
                row[..pitch],
                "width {width} row {y}"
            );
        }

        // BlackIs1 turns every byte around.
        let mut decoder =
            create_decoder(&src[..], width as i32, 60, -1, false, false, true, 0, 0).unwrap();
        let inverted: Vec<u8> = rows[5].iter().map(|byte| !byte).collect();
        assert_eq!(decoder.get_scanline(5), inverted);
    }
}

#[test]
fn fax_g4_decode_from_a_bit_position() {
    let width = 100usize;
    let rows = test_image(width, 12);
    let mut bits = Bits::default();
    bits.put(0b101, 3);
    let white = vec![0xffu8; rows[0].len()];
    for (y, row) in rows.iter().enumerate() {
        let reference = if y == 0 { &white } else { &rows[y - 1] };
        encode_2d(&mut bits, row, reference, width as i32);
    }
    let coded_end = bits.count;
    let src = bits.bytes;
    let pitch = 13;
    let mut dest = vec![0u8; pitch * 12];
    let end = fax_g4_decode(&src, 3, 100, 12, pitch as i32, &mut dest);
    assert_eq!(end as usize, coded_end);
    for (y, row) in rows.iter().enumerate() {
        assert_eq!(dest[y * pitch..(y + 1) * pitch], row[..pitch], "row {y}");
    }
}

#[test]
fn fax_g4_decode_odd_arguments() {
    let mut dest = vec![0u8; 16];
    // No pitch: nothing is decoded.
    assert_eq!(fax_g4_decode(&FAX_G4_DATA, 5, 8, 2, 0, &mut dest), 5);
    assert_eq!(fax_g4_decode(&FAX_G4_DATA, 5, 8, 2, -3, &mut dest), 5);
    // A destination that is too small: the rows that fit.
    let end_two = fax_g4_decode(&FAX_G4_DATA, 0, 64, 2, 8, &mut dest);
    let end_many = fax_g4_decode(&FAX_G4_DATA, 0, 64, 100, 8, &mut dest);
    assert_eq!(end_two, end_many);
    // A width that the pitch cannot hold, and widths that are no widths.
    fax_g4_decode(&FAX_G4_DATA, 0, 548, 2, 8, &mut dest);
    fax_g4_decode(&FAX_G4_DATA, 0, 0, 2, 8, &mut dest);
    fax_g4_decode(&FAX_G4_DATA, 0, -7, 2, 8, &mut dest);
    // A position past the data, and before it.
    assert_eq!(
        fax_g4_decode(&FAX_G4_DATA, 100_000, 64, 2, 8, &mut dest),
        100_000
    );
    assert_eq!(fax_g4_decode(&FAX_G4_DATA, -1, 64, 2, 8, &mut dest), -1);
    // No data.
    assert_eq!(fax_g4_decode(&[], 0, 64, 2, 8, &mut dest), 0);
    assert_eq!(dest, [0xff; 16]);
}

#[test]
fn group3_1d_round_trip() {
    for width in [1usize, 8, 33, 200, 1728, 2600] {
        let rows = test_image(width, 40);

        // Rows one after another.
        let mut bits = Bits::default();
        for row in &rows {
            encode_1d(&mut bits, row, width);
        }
        let src = bits.bytes;
        let mut decoder =
            create_decoder(&src[..], width as i32, 40, 0, false, false, false, 0, 0).unwrap();
        check_rows(decoder.as_mut(), &rows);
        assert_eq!(decoder.get_src_offset() as usize, src.len());

        // Each row starting on a byte boundary.
        let mut bits = Bits::default();
        for row in &rows {
            encode_1d(&mut bits, row, width);
            bits.align();
        }
        let src = bits.bytes;
        let mut decoder =
            create_decoder(&src[..], width as i32, 40, 0, false, true, false, 0, 0).unwrap();
        check_rows(decoder.as_mut(), &rows);

        // Each row after an end-of-line code.
        let mut bits = Bits::default();
        for row in &rows {
            bits.put(1, 12);
            encode_1d(&mut bits, row, width);
        }
        bits.put(1, 12);
        let src = bits.bytes;
        let mut decoder =
            create_decoder(&src[..], width as i32, 40, 0, true, false, false, 0, 0).unwrap();
        check_rows(decoder.as_mut(), &rows);
        // Without being told about them, too: the decoder looks for one
        // before every row.
        let mut decoder =
            create_decoder(&src[..], width as i32, 40, 0, false, false, false, 0, 0).unwrap();
        check_rows(decoder.as_mut(), &rows);
    }
}

#[test]
fn group3_2d_round_trip() {
    // K > 0: after each end-of-line code a bit that says whether the row is
    // coded in one dimension (1) or two (0).
    for width in [9usize, 200, 1728] {
        let rows = test_image(width, 40);
        let mut bits = Bits::default();
        for (y, row) in rows.iter().enumerate() {
            bits.put(1, 12);
            if y % 4 == 0 {
                bits.put(1, 1);
                encode_1d(&mut bits, row, width);
            } else {
                bits.put(0, 1);
                encode_2d(&mut bits, row, &rows[y - 1], width as i32);
            }
        }
        bits.put(1, 12);
        let src = bits.bytes;
        let mut decoder =
            create_decoder(&src[..], width as i32, 40, 4, true, false, false, 0, 0).unwrap();
        check_rows(decoder.as_mut(), &rows);
    }
}

#[test]
fn columns_and_rows_take_the_place_of_width_and_height() {
    let mut decoder =
        create_decoder(&FAX_1D_DATA[..], 10, 10, 0, false, false, false, 44, 46).unwrap();
    assert_eq!(44, decoder.get_width());
    assert_eq!(46, decoder.get_height());
    assert_eq!(1, decoder.count_comps());
    assert_eq!(1, decoder.get_bpc());
    assert_eq!(8, decoder.get_pitch());
    assert_eq!(8, decoder.get_scanline(0).len());
}

#[test]
fn damaged_data_does_not_panic() {
    // Every kind of decoder over data that is not fax data at all.
    let mut state = 1u32;
    let noise: Vec<u8> = (0..4000)
        .map(|_| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 16) as u8
        })
        .collect();
    for k in [-1, 0, 3] {
        for (end_of_line, byte_align, black) in [
            (false, false, false),
            (true, false, true),
            (false, true, false),
            (true, true, true),
        ] {
            for width in [1, 17, 64, 1000, 65535] {
                let mut decoder = create_decoder(
                    &noise[..],
                    width,
                    300,
                    k,
                    end_of_line,
                    byte_align,
                    black,
                    0,
                    0,
                )
                .unwrap();
                for row in 0..300 {
                    let line = decoder.get_scanline(row);
                    assert!(line.is_empty() || line.len() == decoder.get_pitch() as usize);
                }
                assert!(decoder.get_src_offset() as usize <= noise.len());
            }
        }
    }
    let mut dest = vec![0u8; 125 * 50];
    for start in [0, 1, 7, 1000] {
        let end = fax_g4_decode(&noise, start, 1000, 50, 125, &mut dest);
        assert!(end >= start);
    }
}
