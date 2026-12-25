// Copyright 2023 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxcodec/flate/flatemodule_unittest.cpp

use super::*;

/// `FlateModule::FlateOrLZWDecode(false, input, false, 0, 0, 0, 0, 0)`
fn flate_decode(input: &[u8]) -> DataAndBytesConsumed {
    flate_or_lzw_decode(false, input, false, 0, 0, 0, 0, 0)
}

// NOTE: python's zlib.compress() and zlib.decompress() may be useful for
// external validation of the FlateDncode/FlateEecode test cases.
#[test]
fn decode() {
    let flate_decode_cases: [(&[u8], &[u8], u32); 7] = [
        (b"", b"", 0),
        (b"preposterous nonsense", b"", 2),
        (b"\x78\x9c\x03\x00\x00\x00\x00\x01", b"", 8),
        (b"\x78\x9c\x53\x00\x00\x00\x21\x00\x21", b" ", 9),
        (b"\x78\x9c\x33\x34\x32\x06\x00\x01\x2d\x00\x97", b"123", 11),
        (b"\x78\x9c\x63\xf8\x0f\x00\x01\x01\x01\x00", b"\x00\xff", 10),
        (
            b"\x78\x9c\x33\x54\x30\x00\x42\x5d\x43\x05\x23\x4b\x05\x73\x33\x63\
              \x85\xe4\x5c\x2e\x90\x80\xa9\xa9\xa9\x82\xb9\xb1\xa9\x42\x51\x2a\
              \x57\xb8\x42\x1e\x57\x21\x92\xa0\x89\x9e\xb1\xa5\x09\x92\x84\x9e\
              \x85\x81\x81\x25\xd8\x14\x24\x26\xd0\x18\x43\x05\x10\x0c\x72\x57\
              \x80\x30\x8a\xd2\xb9\xf4\xdd\x0d\x14\xd2\x8b\xc1\x46\x99\x59\x1a\
              \x2b\x58\x1a\x9a\x83\x8c\x49\xe3\x0a\x04\x42\x00\x37\x4c\x1b\x42",
            b"1 0 0 -1 29 763 cm\n0 0 555 735 re\nW n\nq\n0 0 555 734.394 re\n\
              W n\nq\n0.8009 0 0 0.8009 0 0 cm\n1 1 1 RG 1 1 1 rg\n/G0 gs\n\
              0 0 693 917 re\nf\nQ\nQ\n",
            96,
        ),
    ];
    for (i, (input, expected, processed_size)) in flate_decode_cases.iter().enumerate() {
        let result = flate_decode(input);
        assert_eq!(*processed_size, result.bytes_consumed, " for case {i}");
        assert_eq!(*expected, result.data, " for case {i}");
    }
}

// `TEST(FlateModule, Encode)` is not ported: there is no encoder.

#[test]
fn lzw_decode() {
    // Encoded LZW stream for "AB":
    // Codes: 256 (Clear Table), 65 ('A'), 66 ('B'), 257 (EOD)
    const LZW_INPUT: [u8; 5] = [0x80, 0x10, 0x48, 0x50, 0x10];
    const EXPECTED: [u8; 2] = *b"AB";

    let result = flate_or_lzw_decode(true, &LZW_INPUT, false, 0, 0, 0, 0, 0);
    assert_eq!(result.data, EXPECTED);
    assert_eq!(5, result.bytes_consumed);
}

#[test]
fn create_decoder_png_predictor_rewind() {
    // 2x2 RGB image encoded with PNG Paeth filter (tag 4) on each row.
    const RAW_INPUT: [u8; 14] = [
        4, 80, 140, 200, 0, 0, 0, // Row 0
        4, 0, 0, 0, 0, 0, 0, // Row 1
    ];
    const EXPECTED_ROW: [u8; 6] = [80, 140, 200, 80, 140, 200];

    // `FlateModule::Encode(kRawInput)`, which is zlib's `compress()`.
    const ENCODED: [u8; 18] = [
        0x78, 0x9c, 0x63, 0x09, 0xe8, 0x39, 0xc1, 0xc0, 0xc0, 0xc0, 0xc2, 0x00, 0x06, 0x00, 0x13,
        0x9a, 0x01, 0xad,
    ];
    assert_eq!(flate_decode(&ENCODED).data, RAW_INPUT);

    let mut decoder = create_decoder(&ENCODED[..], 2, 2, 3, 8, 15, 3, 8, 2).unwrap();

    assert_eq!(decoder.get_scanline(0), EXPECTED_ROW);
    assert_eq!(decoder.get_scanline(1), EXPECTED_ROW);

    // Reading scanline 0 again rewinds the decoder.
    assert_eq!(decoder.get_scanline(0), EXPECTED_ROW);
    assert_eq!(decoder.get_scanline(1), EXPECTED_ROW);
}

// The tests from here on are not in PDFium.

fn fnv(data: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in data {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
    }
    hash
}

fn unhex(hex: &str) -> Vec<u8> {
    if hex == "-" {
        return Vec::new();
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

/// What PDFium's `FlateOrLZWDecode` and `FlateScanlineDecoder` give with the
/// real zlib; see tests/resources/gen_flate_vectors.py.
struct ZlibVector {
    line: usize,
    /// `U`: the whole buffer; `S`: 20 rows.
    kind: char,
    /// The size estimate for `U`, the pitch for `S`.
    parameter: u32,
    src: Vec<u8>,
    total_in: u32,
    out_len: usize,
    out_hash: u64,
}

fn zlib_vectors() -> Vec<ZlibVector> {
    include_str!("../../tests/resources/flate_zlib_vectors.txt")
        .lines()
        .enumerate()
        .map(|(index, text)| {
            let fields: Vec<&str> = text.split(' ').collect();
            ZlibVector {
                line: index + 1,
                kind: fields[0].chars().next().unwrap(),
                parameter: fields[1].parse().unwrap(),
                src: unhex(fields[2]),
                total_in: fields[3].parse().unwrap(),
                out_len: fields[4].parse().unwrap(),
                out_hash: u64::from_str_radix(fields[5], 16).unwrap(),
            }
        })
        .collect()
}

/// Runs a vector. Returns whether the output and the input position are those
/// of zlib.
fn run_zlib_vector(vector: &ZlibVector) -> (bool, bool) {
    match vector.kind {
        'U' => {
            let result =
                flate_or_lzw_decode(false, &vector.src, false, 0, 0, 0, 0, vector.parameter);
            (
                result.data.len() == vector.out_len && fnv(&result.data) == vector.out_hash,
                result.bytes_consumed == vector.total_in,
            )
        }
        'S' => {
            let pitch = vector.parameter as i32;
            let mut decoder = create_decoder(&vector.src[..], pitch, 20, 1, 8, 0, 0, 0, 0).unwrap();
            let mut out = Vec::new();
            for row in 0..20 {
                out.extend_from_slice(decoder.get_scanline(row));
            }
            (
                out.len() == vector.out_len && fnv(&out) == vector.out_hash,
                decoder.get_src_offset() == vector.total_in,
            )
        }
        _ => panic!("line {}", vector.line),
    }
}

/// True if the source is one of the generator's deliberately damaged streams:
/// those are the lines after the first twelve of each group that are neither
/// whole nor a prefix. Simpler: a stream is undamaged if zlib read it to its
/// end or ran out of input.
fn is_damaged(vector: &ZlibVector, whole: &[Vec<u8>]) -> bool {
    !whole
        .iter()
        .any(|stream| stream.starts_with(&vector.src) || vector.src.starts_with(stream))
}

#[test]
fn same_as_zlib() {
    let vectors = zlib_vectors();
    assert_eq!(vectors.len(), 977);
    // The undamaged streams are the ones decoded with estimate 0 whose input
    // position is their whole length; everything else is one of them cut off
    // or followed by something, or a damaged copy.
    let whole: Vec<Vec<u8>> = vectors
        .iter()
        .filter(|v| v.kind == 'U' && v.parameter == 0 && v.total_in as usize == v.src.len())
        .filter(|v| miniz_oxide::inflate::decompress_to_vec_zlib(&v.src).is_ok())
        .map(|v| v.src.clone())
        .collect();
    assert!(whole.len() >= 26, "{}", whole.len());

    let mut undamaged = 0;
    let mut damaged = 0;
    let mut damaged_same_output = 0;
    let mut damaged_same_position = 0;
    let mut rows = 0;
    let mut rows_same_position = 0;
    for vector in &vectors {
        let (same_output, same_position) = run_zlib_vector(vector);
        if is_damaged(vector, &whole) {
            damaged += 1;
            damaged_same_output += usize::from(same_output);
            damaged_same_position += usize::from(same_position);
            continue;
        }
        undamaged += 1;
        assert!(
            same_output,
            "output differs from zlib's, line {}",
            vector.line
        );
        if vector.kind == 'U' {
            assert!(
                same_position,
                "bytes consumed differ from zlib's, line {}",
                vector.line
            );
        } else {
            rows += 1;
            rows_same_position += usize::from(same_position);
        }
    }
    println!(
        "{undamaged} whole or cut off streams as zlib ({rows} of them by row, \
         {rows_same_position} with zlib's position); of {damaged} damaged streams \
         {damaged_same_output} gave zlib's output and {damaged_same_position} zlib's position"
    );
    assert_eq!(undamaged, 698);
    assert_eq!(rows_same_position, rows);
    // A damaged stream gives the same bytes as with zlib. Where the two stop
    // reading can differ by a few bytes: they keep different numbers of
    // unread bits.
    assert_eq!(damaged_same_output, damaged);
    assert_eq!((damaged, damaged_same_position), (279, 267));
}

/// Pseudo-random bytes that compress a little.
fn test_data(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|i| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if i % 7 < 3 {
                (state >> 16) as u8
            } else {
                (i / 5) as u8
            }
        })
        .collect()
}

fn zlib_compress(data: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(data, 6)
}

#[test]
fn decode_grows_by_the_estimate() {
    let data = test_data(100_000, 1);
    let src = zlib_compress(&data);
    for estimate in [0, 1, 3, 4096, 99_999, 100_000, 100_001, 50_000_000] {
        let result = flate_or_lzw_decode(false, &src, false, 0, 0, 0, 0, estimate);
        assert!(result.data == data, "estimate {estimate}");
        assert_eq!(
            result.bytes_consumed as usize,
            src.len(),
            "estimate {estimate}"
        );
    }
}

#[test]
fn decode_stops_at_the_end_of_the_stream() {
    let data = test_data(5000, 2);
    let mut src = zlib_compress(&data);
    let stream_len = src.len();
    src.extend_from_slice(b"\nendstream\nendobj\n");
    let result = flate_decode(&src);
    assert_eq!(result.data, data);
    assert_eq!(result.bytes_consumed as usize, stream_len);
}

#[test]
fn decode_keeps_what_a_cut_off_stream_gives() {
    let data = test_data(20_000, 3);
    let src = zlib_compress(&data);
    let mut last_len = 0;
    for cut in (0..src.len()).step_by(97) {
        let result = flate_decode(&src[..cut]);
        assert_eq!(result.bytes_consumed as usize, cut, "cut {cut}");
        assert!(data.starts_with(&result.data), "cut {cut}");
        assert!(result.data.len() >= last_len, "cut {cut}");
        last_len = result.data.len();
    }
    assert!(last_len > 15_000);
}

#[test]
fn decode_keeps_what_comes_before_damage() {
    let data = test_data(20_000, 4);
    let mut src = zlib_compress(&data);
    let middle = src.len() / 2;
    for byte in &mut src[middle..middle + 16] {
        *byte = 0xff;
    }
    let result = flate_decode(&src);
    assert!(result.data.len() > 1000);
    // What came out before the damage is right.
    let good = result.data.len().min(8000);
    assert_eq!(result.data[..good], data[..good]);
    assert_ne!(result.bytes_consumed, FX_INVALID_OFFSET);
}

#[test]
fn decode_with_predictor() {
    // Two rows of one RGB pixel and a half... no: two rows of two RGB pixels.
    let raw = [
        1, 10, 20, 30, 1, 1, 1, // Sub
        2, 1, 2, 3, 4, 5, 6, // Up
    ];
    let src = zlib_compress(&raw);
    let result = flate_or_lzw_decode(false, &src, false, 12, 3, 8, 2, 0);
    assert_eq!(
        result.data,
        [10, 20, 30, 11, 21, 31, 11, 22, 33, 15, 26, 37]
    );
    assert_eq!(result.bytes_consumed as usize, src.len());

    // Parameters that make no sense: the data as it was decoded, and no
    // offset.
    let result = flate_or_lzw_decode(false, &src, false, 12, 0, 8, 2, 0);
    assert_eq!(result.data, raw);
    assert_eq!(result.bytes_consumed, FX_INVALID_OFFSET);
}

/// Packs LZW codes of the given widths, most significant bit first.
fn pack_lzw(codes: &[(u32, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut acc: u64 = 0;
    let mut bits = 0;
    for (code, width) in codes {
        acc = (acc << width) | u64::from(*code);
        bits += width;
        while bits >= 8 {
            out.push((acc >> (bits - 8)) as u8);
            bits -= 8;
        }
    }
    if bits > 0 {
        out.push((acc << (8 - bits)) as u8);
    }
    out
}

/// A plain LZW encoder, for the tests. The width of a code is the one the
/// decoder has after the codes before it: it adds a table entry with every
/// code but the first after a clear code.
fn lzw_encode(data: &[u8], early_change: bool) -> Vec<u8> {
    use std::collections::HashMap;
    let early = u32::from(early_change);
    let width = |codes_since_clear: u32| {
        let next = 258 + codes_since_clear.saturating_sub(1) + early;
        if next >= 2048 {
            12
        } else if next >= 1024 {
            11
        } else if next >= 512 {
            10
        } else {
            9
        }
    };
    let mut codes = vec![(256u32, 9u32)];
    let mut table: HashMap<Vec<u8>, u32> = HashMap::new();
    let mut codes_since_clear = 0u32;
    let mut current: Vec<u8> = Vec::new();
    let code_of = |table: &HashMap<Vec<u8>, u32>, string: &[u8]| {
        if string.len() == 1 {
            u32::from(string[0])
        } else {
            table[string]
        }
    };
    for byte in data {
        let mut candidate = current.clone();
        candidate.push(*byte);
        if candidate.len() == 1 || table.contains_key(&candidate) {
            current = candidate;
            continue;
        }
        codes.push((code_of(&table, &current), width(codes_since_clear)));
        codes_since_clear += 1;
        table.insert(candidate, 258 + table.len() as u32);
        if table.len() == 3800 {
            codes.push((256, width(codes_since_clear)));
            table.clear();
            codes_since_clear = 0;
        }
        current = vec![*byte];
    }
    if !current.is_empty() {
        codes.push((code_of(&table, &current), width(codes_since_clear)));
        codes_since_clear += 1;
    }
    codes.push((257, width(codes_since_clear)));
    pack_lzw(&codes)
}

#[test]
fn lzw_decode_long() {
    // Enough to go through every code width and a table reset.
    let mut data = Vec::new();
    let mut state = 99u32;
    while data.len() < 60_000 {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let run = (state >> 20) % 9 + 1;
        for _ in 0..run {
            data.push((state >> 16) as u8 % 23);
        }
    }
    for early_change in [true, false] {
        let src = lzw_encode(&data, early_change);
        let result = flate_or_lzw_decode(true, &src, early_change, 0, 0, 0, 0, 0);
        assert!(result.data == data, "early change {early_change}");
        assert_eq!(result.bytes_consumed as usize, src.len());
    }
}

#[test]
fn lzw_decode_repeated_string() {
    // "aaaa": 'a', then code 258 before it is in the table (the string is the
    // last one plus its own first byte), then 'a'.
    let src = pack_lzw(&[(256, 9), (97, 9), (258, 9), (97, 9), (257, 9)]);
    let result = flate_or_lzw_decode(true, &src, true, 0, 0, 0, 0, 0);
    assert_eq!(result.data, b"aaaa");
}

#[test]
fn lzw_decode_failures() {
    // Nothing decoded.
    let result = flate_or_lzw_decode(true, &[], true, 0, 0, 0, 0, 0);
    assert!(result.data.is_empty());
    assert_eq!(result.bytes_consumed, FX_INVALID_OFFSET);

    // Only an end of data code.
    let src = pack_lzw(&[(257, 9)]);
    let result = flate_or_lzw_decode(true, &src, true, 0, 0, 0, 0, 0);
    assert!(result.data.is_empty());
    assert_eq!(result.bytes_consumed, FX_INVALID_OFFSET);

    // A table code with nothing before it.
    let src = pack_lzw(&[(256, 9), (300, 9), (65, 9)]);
    let result = flate_or_lzw_decode(true, &src, true, 0, 0, 0, 0, 0);
    assert!(result.data.is_empty());
    assert_eq!(result.bytes_consumed, FX_INVALID_OFFSET);

    // No end of data code: what there is.
    let src = pack_lzw(&[(65, 9), (66, 9)]);
    let result = flate_or_lzw_decode(true, &src, true, 0, 0, 0, 0, 0);
    assert_eq!(result.data, b"AB");
    assert_eq!(result.bytes_consumed, 3);

    // A code far past the table after a table code: the decoder stops there
    // and keeps what it has.
    let src = pack_lzw(&[(65, 9), (66, 9), (258, 9), (400, 9), (500, 9), (67, 9)]);
    let result = flate_or_lzw_decode(true, &src, true, 0, 0, 0, 0, 0);
    assert_eq!(&result.data[..4], b"ABAB");
    assert_ne!(result.bytes_consumed, FX_INVALID_OFFSET);
}

#[test]
fn lzw_decode_with_predictor() {
    let raw = [1, 2, 3, 1, 1, 1, 10, 20, 30, 5, 5, 5];
    let src = lzw_encode(&raw, true);
    let result = flate_or_lzw_decode(true, &src, true, 2, 3, 8, 2, 0);
    assert_eq!(result.data, [1, 2, 3, 2, 3, 4, 10, 20, 30, 15, 25, 35]);
}

#[test]
fn scanline_decoder_plain() {
    let width = 37;
    let height = 500;
    let data = test_data(width * 3 * height, 5);
    let src = zlib_compress(&data);
    let mut decoder =
        create_decoder(src.clone(), width as i32, height as i32, 3, 8, 0, 0, 0, 0).unwrap();
    assert_eq!(decoder.get_width(), 37);
    assert_eq!(decoder.get_height(), 500);
    assert_eq!(decoder.count_comps(), 3);
    assert_eq!(decoder.get_bpc(), 8);
    assert_eq!(decoder.get_pitch(), 111);
    assert_eq!(decoder.get_src_offset(), 0);
    for row in 0..height {
        assert_eq!(
            decoder.get_scanline(row as i32),
            &data[row * 111..(row + 1) * 111],
            "row {row}"
        );
    }
    assert_eq!(decoder.get_src_offset() as usize, src.len());
    // Past the data: zeros, as PDFium gives.
    assert_eq!(decoder.get_scanline(height as i32), [0u8; 111]);
    // Back to an earlier row.
    assert_eq!(decoder.get_scanline(3), &data[333..444]);
    assert!(!decoder.skip_to_scanline(400, None));
    assert_eq!(decoder.get_scanline(400), &data[400 * 111..401 * 111]);
}

#[test]
fn scanline_decoder_cut_off() {
    let data = test_data(64 * 100, 6);
    let src = zlib_compress(&data);
    let cut = &src[..src.len() / 2];
    let mut decoder = create_decoder(cut, 64, 100, 1, 8, 0, 0, 0, 0).unwrap();
    let mut good_rows = 0;
    let mut partial_row = false;
    for row in 0..100usize {
        let line = decoder.get_scanline(row as i32);
        assert_eq!(line.len(), 64);
        let expected = &data[row * 64..(row + 1) * 64];
        if line == expected {
            assert!(!partial_row, "row {row}");
            good_rows += 1;
        } else {
            // The row where the data ends: a prefix of it, then zeros. After
            // it only zeros.
            let prefix = line
                .iter()
                .zip(expected)
                .take_while(|(a, b)| a == b)
                .count();
            assert!(line[prefix..].iter().all(|b| *b == 0), "row {row}");
            if partial_row {
                assert!(line.iter().all(|b| *b == 0), "row {row}");
            }
            partial_row = true;
        }
    }
    assert!(good_rows > 20 && good_rows < 90, "{good_rows}");
    assert_eq!(decoder.get_src_offset() as usize, cut.len());
}

#[test]
fn scanline_decoder_png_predictor() {
    // Rows of 5 RGB pixels, each with a different filter.
    let width = 5usize;
    let height = 40usize;
    let pitch = width * 3;
    let data = test_data(pitch * height, 7);
    let mut filtered = Vec::new();
    for row in 0..height {
        let tag = (row % 5) as u8;
        let cur = &data[row * pitch..(row + 1) * pitch];
        let up = if row == 0 {
            vec![0; pitch]
        } else {
            data[(row - 1) * pitch..row * pitch].to_vec()
        };
        filtered.push(tag);
        for i in 0..pitch {
            let left = if i >= 3 { cur[i - 3] } else { 0 };
            let upper_left = if i >= 3 { up[i - 3] } else { 0 };
            let predicted = match tag {
                1 => left,
                2 => up[i],
                3 => ((u32::from(left) + u32::from(up[i])) / 2) as u8,
                4 => {
                    let p = i32::from(left) + i32::from(up[i]) - i32::from(upper_left);
                    let pa = (p - i32::from(left)).abs();
                    let pb = (p - i32::from(up[i])).abs();
                    let pc = (p - i32::from(upper_left)).abs();
                    if pa <= pb && pa <= pc {
                        left
                    } else if pb <= pc {
                        up[i]
                    } else {
                        upper_left
                    }
                }
                _ => 0,
            };
            filtered.push(cur[i].wrapping_sub(predicted));
        }
    }
    let src = zlib_compress(&filtered);

    // The whole buffer.
    let result = flate_or_lzw_decode(false, &src, false, 15, 3, 8, width as i32, 0);
    assert_eq!(result.data, data);

    // By row, the predictor's rows being the image's rows.
    let mut decoder = create_decoder(
        &src[..],
        width as i32,
        height as i32,
        3,
        8,
        15,
        3,
        8,
        width as i32,
    )
    .unwrap();
    for row in 0..height {
        assert_eq!(
            decoder.get_scanline(row as i32),
            &data[row * pitch..(row + 1) * pitch],
            "row {row}"
        );
    }
    assert_eq!(decoder.get_scanline(2), &data[2 * pitch..3 * pitch]);

    // Predictor parameters left out: taken from the image.
    let mut decoder =
        create_decoder(&src[..], width as i32, height as i32, 3, 8, 15, 0, 0, 0).unwrap();
    assert_eq!(decoder.get_scanline(7), &data[7 * pitch..8 * pitch]);

    // By row, the image's rows being three of the predictor's rows and a bit
    // (the same bytes seen as an image 16 grey pixels wide).
    let mut decoder = create_decoder(&src[..], 16, 37, 1, 8, 15, 3, 8, width as i32).unwrap();
    for row in 0..37usize {
        assert_eq!(
            decoder.get_scanline(row as i32),
            &data[row * 16..(row + 1) * 16],
            "row {row}"
        );
    }
    assert_eq!(decoder.get_scanline(0), &data[..16]);
    assert_eq!(decoder.get_scanline(5), &data[80..96]);

    // And the other way around: rows of 4 bytes.
    let mut decoder = create_decoder(&src[..], 4, 150, 1, 8, 15, 3, 8, width as i32).unwrap();
    for row in 0..150usize {
        assert_eq!(
            decoder.get_scanline(row as i32),
            &data[row * 4..(row + 1) * 4],
            "row {row}"
        );
    }
}

#[test]
fn scanline_decoder_tiff_predictor() {
    let width = 6usize;
    let height = 30usize;
    let pitch = width * 3;
    let data = test_data(pitch * height, 8);
    let mut filtered = Vec::new();
    for row in data.chunks(pitch) {
        for i in 0..pitch {
            filtered.push(if i >= 3 {
                row[i].wrapping_sub(row[i - 3])
            } else {
                row[i]
            });
        }
    }
    let src = zlib_compress(&filtered);

    let result = flate_or_lzw_decode(false, &src, false, 2, 3, 8, width as i32, 0);
    assert_eq!(result.data, data);

    let mut decoder = create_decoder(
        &src[..],
        width as i32,
        height as i32,
        3,
        8,
        2,
        3,
        8,
        width as i32,
    )
    .unwrap();
    for row in 0..height {
        assert_eq!(
            decoder.get_scanline(row as i32),
            &data[row * pitch..(row + 1) * pitch],
            "row {row}"
        );
    }

    // Image rows of another length than the predictor's.
    let mut decoder = create_decoder(&src[..], 10, 54, 1, 8, 2, 3, 8, width as i32).unwrap();
    for row in 0..54usize {
        assert_eq!(
            decoder.get_scanline(row as i32),
            &data[row * 10..(row + 1) * 10],
            "row {row}"
        );
    }
}

#[test]
fn create_decoder_impossible_sizes() {
    assert!(create_decoder(&[][..], -1, 1, 3, 8, 0, 0, 0, 0).is_none());
    assert!(create_decoder(&[][..], i32::MAX, 1, 4, 16, 0, 0, 0, 0).is_none());
    assert!(create_decoder(&[][..], 1, 1, -1, 8, 0, 0, 0, 0).is_none());
    assert!(create_decoder(&[][..], 1, 1, 1, 8, 15, 1, 8, -5).is_none());
    // No width: rows without bytes.
    let mut decoder = create_decoder(&[][..], 0, 1, 1, 8, 0, 0, 0, 0).unwrap();
    assert!(decoder.get_scanline(0).is_empty());
    let mut decoder = create_decoder(&[][..], 0, 1, 1, 8, 15, 0, 0, 0).unwrap();
    assert!(decoder.get_scanline(0).is_empty());
    // No data: rows of zeros.
    let mut decoder = create_decoder(&[][..], 2, 2, 1, 8, 12, 1, 8, 2).unwrap();
    assert_eq!(decoder.get_scanline(1), [0, 0]);
    assert_eq!(decoder.get_src_offset(), 0);
}
