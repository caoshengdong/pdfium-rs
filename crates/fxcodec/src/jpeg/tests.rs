// Copyright 2026 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxcodec/jpeg/jpegmodule_unittest.cpp

use super::*;

const MONA_LISA: &[u8] = include_bytes!("../../tests/resources/mona_lisa.jpg");

const EMPTY: &[u8] = &[];

#[test]
fn load_info_invalid() {
    assert!(load_info(EMPTY).is_none());

    let invalid = [0x00, 0x01, 0x02, 0x03];
    assert!(load_info(&invalid).is_none());
}

#[test]
fn load_info_valid() {
    let info = load_info(MONA_LISA).unwrap();
    assert_eq!(120, info.width);
    assert_eq!(120, info.height);
    assert_eq!(3, info.num_components);
    assert_eq!(8, info.bits_per_components);
}

#[test]
fn create_decoder_invalid() {
    assert!(create_decoder(EMPTY, 120, 120, 3, true, 1, false).is_none());

    let invalid = [0x00, 0x01, 0x02, 0x03];
    assert!(create_decoder(&invalid[..], 120, 120, 3, true, 1, false).is_none());
}

#[test]
fn create_decoder_valid() {
    let mut decoder = create_decoder(MONA_LISA, 120, 120, 3, true, 1, false).unwrap();
    assert_eq!(120, decoder.get_width());
    assert_eq!(120, decoder.get_height());
    assert_eq!(3, decoder.count_comps());
    assert_eq!(8, decoder.get_bpc());

    for line in 0..120 {
        let scanline = decoder.get_scanline(line);
        assert!(!scanline.is_empty(), "line {line}");
        assert!(scanline.len() >= 360, "line {line}");
    }

    // Out of range scanline line index.
    assert!(decoder.get_scanline(120).is_empty());

    // Rewind and re-read line 0.
    let scanline0 = decoder.get_scanline(0);
    assert!(!scanline0.is_empty());
    assert!(scanline0.len() >= 360);
}

// `RewindMismatchedDimensionsFails`, `RewindMismatchedComponentsFails`,
// `RewindCorruptedDataFails` and `RewindFailureIsSticky` change the data
// under a decoder that exists. A decoder here holds its data, or borrows it
// so that nothing can change it, and these tests have nothing to test.

#[test]
fn create_decoder_downscaled() {
    for (scale_denom, size) in [(2u32, 60usize), (4, 30), (8, 15)] {
        let mut decoder = create_decoder(MONA_LISA, 120, 120, 3, true, scale_denom, false).unwrap();
        assert_eq!(size as i32, decoder.get_width());
        assert_eq!(size as i32, decoder.get_height());

        for line in 0..size {
            let scanline = decoder.get_scanline(line as i32);
            assert!(!scanline.is_empty(), "line {line}");
            assert!(scanline.len() >= size * 3, "line {line}");
        }
    }
}

#[test]
fn create_decoder_bgr_output() {
    let mut rgb_decoder = create_decoder(MONA_LISA, 120, 120, 3, true, 1, false).unwrap();
    assert!(!rgb_decoder.scanlines_are_bgr());

    let mut bgr_decoder = create_decoder(MONA_LISA, 120, 120, 3, true, 1, true).unwrap();

    // The request is honoured here, as with libjpeg-turbo: every scanline
    // must hold exactly the RGB decode's samples with the red and blue
    // positions exchanged.
    assert!(bgr_decoder.scanlines_are_bgr());
    assert_eq!(3, bgr_decoder.count_comps());
    assert_eq!(8, bgr_decoder.get_bpc());
    for line in 0..120 {
        let rgb_bytes = rgb_decoder.get_scanline(line);
        let bgr_bytes = bgr_decoder.get_scanline(line);
        assert_eq!(360, rgb_bytes.len(), "line {line}");
        assert_eq!(360, bgr_bytes.len(), "line {line}");
        let (rgb_pixels, bgr_pixels) = (rgb_bytes.as_chunks::<3>().0, bgr_bytes.as_chunks::<3>().0);
        for (i, (rgb, bgr)) in rgb_pixels.iter().zip(bgr_pixels).enumerate() {
            assert_eq!(rgb[0], bgr[2], "line {line} px {i}");
            assert_eq!(rgb[1], bgr[1], "line {line} px {i}");
            assert_eq!(rgb[2], bgr[0], "line {line} px {i}");
        }
    }
}

// The tests from here on are not in PDFium.

/// The test files of tests/resources/jpeg (see gen_jpeg.py there).
fn test_file(name: &str) -> &'static [u8] {
    match name {
        "mona_lisa" => MONA_LISA,
        "rgb420" => include_bytes!("../../tests/resources/jpeg/rgb420.jpg"),
        "rgb422" => include_bytes!("../../tests/resources/jpeg/rgb422.jpg"),
        "rgb444" => include_bytes!("../../tests/resources/jpeg/rgb444.jpg"),
        "prog420" => include_bytes!("../../tests/resources/jpeg/prog420.jpg"),
        "gray" => include_bytes!("../../tests/resources/jpeg/gray.jpg"),
        "cmyk" => include_bytes!("../../tests/resources/jpeg/cmyk.jpg"),
        "ycck" => include_bytes!("../../tests/resources/jpeg/ycck.jpg"),
        "adobe_rgb" => include_bytes!("../../tests/resources/jpeg/adobe_rgb.jpg"),
        "rgb420_64" => include_bytes!("../../tests/resources/jpeg/rgb420_64.jpg"),
        "restart" => include_bytes!("../../tests/resources/jpeg/restart.jpg"),
        _ => panic!("{name}"),
    }
}

fn fnv(hash: &mut u64, data: &[u8]) {
    for byte in data {
        *hash = (*hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
    }
}

/// All the rows of a decoder, one after another.
fn all_rows(decoder: &mut dyn ScanlineDecoder) -> Vec<u8> {
    let mut rows = Vec::new();
    for line in 0..decoder.get_height() {
        rows.extend_from_slice(decoder.get_scanline(line));
    }
    rows
}

/// What the decoder does with the data of a line of libjpeg_vectors.txt, in
/// the words of that file.
fn run_vector(fields: &[&str]) -> String {
    let number = |index: usize| fields[index].parse::<u32>().unwrap();
    let mut data = Vec::new();
    if number(3) != 0 {
        data.extend_from_slice(b"ID \x00\xff\x00");
    }
    let file = test_file(fields[1]);
    let cut = number(2) as usize;
    data.extend_from_slice(if cut != 0 { &file[..cut] } else { file });
    if number(4) != 0 {
        data.extend_from_slice(b"\x00\x01EI Q\nmore");
    }
    let Some(mut decoder) = create_decoder(
        data,
        number(5),
        number(6),
        number(7) as i32,
        number(8) != 0,
        number(9),
        number(10) != 0,
    ) else {
        return "fail".to_string();
    };
    let head = format!(
        "ok {} {} {} {} {} {}",
        decoder.get_width(),
        decoder.get_height(),
        decoder.count_comps(),
        decoder.get_pitch(),
        i32::from(decoder.scanlines_are_bgr()),
        decoder.get_src_offset()
    );
    assert_eq!(decoder.get_bpc(), 8);
    if !decoder.rewind() {
        return format!("{head} rewindfail");
    }
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut rows = 0;
    for line in 0..decoder.get_height() {
        let scanline = decoder.get_scanline(line);
        if scanline.is_empty() {
            break;
        }
        fnv(&mut hash, scanline);
        rows += 1;
    }
    format!(
        "{head} rows {rows} {} {hash:016x}",
        decoder.get_src_offset()
    )
}

/// How a result compares with libjpeg's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Agreement {
    /// The same in everything.
    Same,
    /// The same but for the source offset after the rows.
    OffsetOnly,
    /// libjpeg makes a decoder that then gives no row; here no decoder is
    /// made.
    NoRowsEitherWay,
    /// The same number of rows with other bytes in them.
    Pixels,
    Other,
}

fn compare(expected: &str, actual: &str) -> Agreement {
    if expected == actual {
        return Agreement::Same;
    }
    let e: Vec<&str> = expected.split(' ').collect();
    let a: Vec<&str> = actual.split(' ').collect();
    let no_rows = |fields: &[&str]| {
        fields[0] == "fail"
            || fields[7] == "rewindfail"
            || (fields[7] == "rows" && fields[8] == "0")
    };
    if no_rows(&e) && no_rows(&a) {
        return Agreement::NoRowsEitherWay;
    }
    if e.len() == 11 && a.len() == 11 && e[..9] == a[..9] {
        return if e[10] == a[10] {
            Agreement::OffsetOnly
        } else {
            Agreement::Pixels
        };
    }
    Agreement::Other
}

/// The decoder against PDFium's on libjpeg-turbo, for the test files whole
/// (in every combination of colour transform, reduction and BGR), with the
/// wrong parameters, and cut off at some 2500 places.
#[test]
fn same_as_libjpeg() {
    use std::collections::BTreeMap;
    let mut counts: BTreeMap<(&str, Agreement), usize> = BTreeMap::new();
    for (index, line) in include_str!("../../tests/resources/jpeg/libjpeg_vectors.txt")
        .lines()
        .enumerate()
    {
        let (case, expected) = line.split_once(" = ").unwrap();
        let fields: Vec<&str> = case.split(' ').collect();
        let actual = run_vector(&fields);
        let agreement = compare(expected, &actual);
        let kind = match (fields[0], fields[1]) {
            ("W", _) => "whole",
            ("P", _) => "parameters",
            ("C", "prog420") => "cut, progressive",
            ("C", "restart") => "cut, restart markers",
            _ => "cut, baseline",
        };
        if agreement == Agreement::Other {
            println!(
                "line {}: {case}\n  libjpeg: {expected}\n  here:    {actual}",
                index + 1
            );
        }
        *counts.entry((kind, agreement)).or_default() += 1;
    }
    for ((kind, agreement), count) in &counts {
        println!("{kind}: {agreement:?} {count}");
    }
    let count =
        |kind: &str, agreement: Agreement| counts.get(&(kind, agreement)).copied().unwrap_or(0);
    let total = |kind: &str| {
        counts
            .iter()
            .filter(|((k, _), _)| *k == kind)
            .map(|(_, n)| n)
            .sum::<usize>()
    };

    // Whole files: every row as libjpeg decodes it, in all 209 cases. In
    // 19 of them (the 4:2:2 file) libjpeg has not read the end-of-image
    // marker when the last row is out, and its offset is 2 less.
    assert_eq!(total("whole"), 209);
    assert_eq!(count("whole", Agreement::Same), 190);
    assert_eq!(count("whole", Agreement::OffsetOnly), 19);
    assert_eq!(total("parameters"), 44);
    assert_eq!(count("parameters", Agreement::Same), 42);
    assert_eq!(count("parameters", Agreement::OffsetOnly), 2);

    // Baseline files cut off: the rows that libjpeg gives, filled up the
    // same way.
    assert_eq!(total("cut, baseline"), CUT_BASELINE.0);
    assert_eq!(count("cut, baseline", Agreement::Same), CUT_BASELINE.1);
    assert_eq!(
        count("cut, baseline", Agreement::NoRowsEitherWay),
        CUT_BASELINE.2
    );
    assert_eq!(count("cut, baseline", Agreement::Pixels), CUT_BASELINE.3);
    assert_eq!(count("cut, baseline", Agreement::Other), 0);

    // With restart markers: libjpeg stops giving rows where a restart
    // marker is missing.
    assert_eq!(total("cut, restart markers"), CUT_RESTART.0);
    assert_eq!(
        count("cut, restart markers", Agreement::Same),
        CUT_RESTART.1
    );
    assert_eq!(
        count("cut, restart markers", Agreement::NoRowsEitherWay),
        CUT_RESTART.2
    );
    assert_eq!(count("cut, restart markers", Agreement::Other), 0);

    // Progressive: cut off inside a marker segment, libjpeg gives nothing,
    // and neither does this. Cut off inside a scan, both give the whole
    // image from what there is, but not the same bytes.
    assert_eq!(total("cut, progressive"), CUT_PROGRESSIVE.0);
    assert_eq!(
        count("cut, progressive", Agreement::Same),
        CUT_PROGRESSIVE.1
    );
    assert_eq!(
        count("cut, progressive", Agreement::NoRowsEitherWay),
        CUT_PROGRESSIVE.2
    );
    assert_eq!(
        count("cut, progressive", Agreement::Pixels),
        CUT_PROGRESSIVE.3
    );
    assert_eq!(count("cut, progressive", Agreement::Other), 0);
}

/// Cut off baseline files: cases, the same, no rows either way, other bytes.
const CUT_BASELINE: (usize, usize, usize, usize) = (2077, 2077, 0, 0);
/// Cut off file with restart markers: cases, the same, no rows either way.
const CUT_RESTART: (usize, usize, usize) = (213, 213, 0);
/// Cut off progressive file: cases, the same, no rows either way, other
/// bytes.
const CUT_PROGRESSIVE: (usize, usize, usize, usize) = (193, 105, 0, 88);

#[test]
fn load_info_of_the_kinds_of_file() {
    // (file, width, height, components, colour transform)
    for (name, width, height, components, color_transform) in [
        ("mona_lisa", 120, 120, 3, true),
        ("rgb420", 40, 24, 3, true),
        ("rgb422", 37, 19, 3, true),
        ("prog420", 40, 24, 3, true),
        ("gray", 33, 17, 1, false),
        ("cmyk", 32, 16, 4, false),
        ("ycck", 32, 16, 4, true),
        ("adobe_rgb", 32, 16, 3, false),
    ] {
        assert_eq!(
            load_info(test_file(name)),
            Some(ImageInfo {
                width,
                height,
                num_components: components,
                bits_per_components: 8,
                color_transform,
            }),
            "{name}"
        );
    }
    // The image is looked for behind junk.
    let mut data = b"junk".to_vec();
    data.extend_from_slice(test_file("gray"));
    assert_eq!(load_info(&data).map(|info| info.width), Some(33));
    // A header without a scan is none.
    assert!(load_info(&test_file("gray")[..300]).is_none());
    assert!(load_info(&[0xff, 0xd8]).is_none());
    assert!(load_info(&[0xff, 0xd8, 0xff, 0xd9]).is_none());
}

#[test]
fn color_transform_parameter() {
    // A JFIF file is YCbCr. Without the transform it comes out as it is.
    let file = test_file("rgb444");
    let rgb = all_rows(
        create_decoder(file, 32, 16, 3, true, 1, false)
            .unwrap()
            .as_mut(),
    );
    let ycc = all_rows(
        create_decoder(file, 32, 16, 3, false, 1, false)
            .unwrap()
            .as_mut(),
    );
    assert_eq!(rgb.len(), ycc.len());
    assert_ne!(rgb, ycc);
    // libjpeg's conversion, on the first pixel.
    let (y, cb, cr) = (
        f64::from(ycc[0]),
        f64::from(ycc[1]) - 128.0,
        f64::from(ycc[2]) - 128.0,
    );
    let expected = [
        y + 1.402 * cr,
        y - 0.344_136 * cb - 0.714_136 * cr,
        y + 1.772 * cb,
    ];
    for (channel, value) in expected.iter().enumerate() {
        assert!(
            (f64::from(rgb[channel]) - value.clamp(0.0, 255.0)).abs() <= 1.0,
            "{channel}"
        );
    }
    // BGR is for RGB only.
    assert!(
        !create_decoder(file, 32, 16, 3, false, 1, true)
            .unwrap()
            .scanlines_are_bgr()
    );

    // An Adobe marker overrides the parameter: RGB stays RGB, and is
    // exchanged if asked for.
    let file = test_file("adobe_rgb");
    let with = all_rows(
        create_decoder(file, 32, 16, 3, true, 1, false)
            .unwrap()
            .as_mut(),
    );
    let without = all_rows(
        create_decoder(file, 32, 16, 3, false, 1, false)
            .unwrap()
            .as_mut(),
    );
    assert_eq!(with, without);
    let mut bgr_decoder = create_decoder(file, 32, 16, 3, false, 1, true).unwrap();
    assert!(bgr_decoder.scanlines_are_bgr());
    let mut bgr = all_rows(bgr_decoder.as_mut());
    crate::fx_codec::reverse_rgb_in_place(&mut bgr, 32 * 16);
    assert_eq!(bgr, with);

    // Four components are CMYK either way; YCCK is converted to it, and the
    // same file told to be CMYK is not.
    let cmyk = all_rows(
        create_decoder(test_file("cmyk"), 32, 16, 4, false, 1, true)
            .unwrap()
            .as_mut(),
    );
    let ycck = all_rows(
        create_decoder(test_file("ycck"), 32, 16, 4, false, 1, true)
            .unwrap()
            .as_mut(),
    );
    assert_eq!(cmyk.len(), 32 * 16 * 4);
    assert_eq!(ycck.len(), cmyk.len());
    assert_ne!(cmyk, ycck);
    // The fourth component is not touched by the conversion.
    let (cmyk_pixels, ycck_pixels) = (cmyk.as_chunks::<4>().0, ycck.as_chunks::<4>().0);
    assert!(
        cmyk_pixels
            .iter()
            .zip(ycck_pixels)
            .all(|(a, b)| a[3] == b[3])
    );

    // Grey.
    let mut decoder = create_decoder(test_file("gray"), 33, 17, 1, true, 1, true).unwrap();
    assert_eq!(decoder.count_comps(), 1);
    assert_eq!(decoder.get_pitch(), 36);
    assert!(!decoder.scanlines_are_bgr());
    assert_eq!(decoder.get_scanline(16).len(), 36);
    assert_eq!(decoder.get_scanline(16)[33..], [0, 0, 0]);
}

#[test]
fn reduced_size_needs_whole_coding_units() {
    // 40 by 24 pixels in units of 16 by 16: not reduced.
    let decoder = create_decoder(test_file("rgb420"), 40, 24, 3, true, 4, false).unwrap();
    assert_eq!((decoder.get_width(), decoder.get_height()), (40, 24));
    // 64 by 48: reduced.
    let decoder = create_decoder(test_file("rgb420_64"), 64, 48, 3, true, 4, false).unwrap();
    assert_eq!((decoder.get_width(), decoder.get_height()), (16, 12));
    assert_eq!(decoder.get_pitch(), 48);
    // Other reductions than libjpeg's are refused.
    assert!(create_decoder(test_file("rgb420_64"), 64, 48, 3, true, 3, false).is_none());
    assert!(create_decoder(test_file("rgb420_64"), 64, 48, 3, true, 0, false).is_none());
    assert!(create_decoder(test_file("rgb420_64"), 64, 48, 3, true, 16, false).is_none());
}

#[test]
fn known_bad_header_with_invalid_height() {
    // The height of the frame is at offset 163 in this file, one of the two
    // places PDFium knows.
    let file = test_file("rgb420");
    assert_eq!(file[158..160], [0xff, 0xc0]);
    assert_eq!(file[163..167], [0, 24, 0, 40]);
    let good = all_rows(
        create_decoder(file, 40, 24, 3, true, 1, false)
            .unwrap()
            .as_mut(),
    );

    let mut bad = file.to_vec();
    bad[163] = 0xff;
    bad[164] = 0xff;
    assert!(load_info(&bad).is_none());
    {
        let mut decoder = create_decoder(&bad[..], 40, 24, 3, true, 1, false).unwrap();
        assert_eq!((decoder.get_width(), decoder.get_height()), (40, 24));
        assert_eq!(all_rows(decoder.as_mut()), good);
    }
    // Not if the width is not the expected one, and not with a height that
    // cannot be.
    assert!(create_decoder(&bad[..], 39, 24, 3, true, 1, false).is_none());
    assert!(create_decoder(&bad[..], 40, 0, 3, true, 1, false).is_none());
    assert!(create_decoder(&bad[..], 40, 70000, 3, true, 1, false).is_none());
    // Not at another place in the file.
    let mut moved = b"\xff\xd8\xff\xe1\x00\x04ab".to_vec();
    moved.extend_from_slice(&bad[2..]);
    assert!(create_decoder(&moved[..], 40, 24, 3, true, 1, false).is_none());
    // A height that is too large but is not 0xffff is left as it is.
    bad[164] = 0xfe;
    assert!(create_decoder(&bad[..], 40, 24, 3, true, 1, false).is_none());
}

#[test]
fn marker_scan() {
    let scan = scan_markers(test_file("restart"));
    assert!(scan.saw_sof && !scan.saw_adobe_marker && !scan.progressive_mode);
    assert_eq!((scan.image_width, scan.image_height), (40, 24));
    assert_eq!((scan.max_h_samp_factor, scan.max_v_samp_factor), (2, 2));
    assert_eq!(scan.num_components, 3);
    assert_eq!(scan.restart_interval, 1);
    assert!(scan.sos.is_some());

    let scan = scan_markers(test_file("ycck"));
    assert!(scan.saw_adobe_marker);
    assert_eq!(scan.num_components, 4);
    assert_eq!(scan.restart_interval, 0);

    assert!(scan_markers(test_file("prog420")).progressive_mode);

    // Data that ends anywhere.
    let file = test_file("prog420");
    for cut in 0..file.len() {
        let scan = scan_markers(&file[..cut]);
        scan.cut_off_input(&file[..cut], 1);
    }
    assert!(!scan_markers(&[]).saw_sof);
}
