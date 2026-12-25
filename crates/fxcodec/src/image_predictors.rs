// Copyright 2026 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxcodec/image_predictors.cpp, image_predictors.h

//! The PNG and TIFF predictors of the Flate and LZW filters
//! (ISO 32000-1:2008, 7.4.4.4), for a whole buffer and for one row.

use crate::data_and_bytes_consumed::DataAndBytesConsumed;
use crate::fxcrt_standin::{FX_INVALID_OFFSET, calculate_pitch8, ceil_div_i32};

/// `fxcodec::PredictorType`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PredictorType {
    /// `kNone`
    None,
    /// `kTiff`
    Tiff,
    /// `kPng`
    Png,
}

/// `fxcodec::GetPredictor`: the kind of predictor a `/Predictor` value
/// selects. Values come from ISO 32000-1:2008, table 10.
pub fn get_predictor(predictor: i32) -> PredictorType {
    if predictor >= 10 {
        return PredictorType::Png;
    }
    if predictor == 2 {
        return PredictorType::Tiff;
    }
    PredictorType::None
}

/// `PaethPredictor`
fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let bc = i32::from(b) - i32::from(c);
    let ac = i32::from(a) - i32::from(c);
    let pa = bc.abs();
    let pb = ac.abs();
    let pc = (ac + bc).abs();
    let bc_best = if pb <= pc { b } else { c };
    if pa <= pb && pa <= pc { a } else { bc_best }
}

/// `PredictSubRest<Bpp>`: the Sub filter after the first pixel, the running
/// channel values carried in a local. `dest` and `src` are one row.
fn predict_sub_rest<const BPP: usize>(dest: &mut [u8], src: &[u8]) {
    let row_size = dest.len();
    if row_size <= BPP {
        return;
    }
    let mut left = [0u8; BPP];
    left.copy_from_slice(&dest[..BPP]);
    for (d, s) in dest[BPP..]
        .as_chunks_mut::<BPP>()
        .0
        .iter_mut()
        .zip(src[BPP..].as_chunks::<BPP>().0)
    {
        for c in 0..BPP {
            left[c] = left[c].wrapping_add(s[c]);
        }
        *d = left;
    }
    for i in (row_size - row_size % BPP)..row_size {
        dest[i] = src[i].wrapping_add(dest[i - BPP]);
    }
}

/// `PredictSubRow`
fn predict_sub_row(dest: &mut [u8], src: &[u8], bpp: usize, lead: usize) {
    // The lead bytes have a zero left neighbor.
    dest[..lead].copy_from_slice(&src[..lead]);
    match bpp {
        1 => predict_sub_rest::<1>(dest, src),
        2 => predict_sub_rest::<2>(dest, src),
        3 => predict_sub_rest::<3>(dest, src),
        4 => predict_sub_rest::<4>(dest, src),
        _ => {
            for i in lead..dest.len() {
                dest[i] = src[i].wrapping_add(dest[i - bpp]);
            }
        }
    }
}

/// `PredictAverageFirstRowRest<Bpp>`
fn predict_average_first_row_rest<const BPP: usize>(dest: &mut [u8], src: &[u8]) {
    let row_size = dest.len();
    if row_size <= BPP {
        return;
    }
    let mut left = [0u8; BPP];
    left.copy_from_slice(&dest[..BPP]);
    for (d, s) in dest[BPP..]
        .as_chunks_mut::<BPP>()
        .0
        .iter_mut()
        .zip(src[BPP..].as_chunks::<BPP>().0)
    {
        for c in 0..BPP {
            left[c] = s[c].wrapping_add(left[c] / 2);
        }
        *d = left;
    }
    for i in (row_size - row_size % BPP)..row_size {
        dest[i] = src[i].wrapping_add(dest[i - BPP] / 2);
    }
}

/// The Average filter's `(up + left) / 2`, computed in `int` as the C++ does.
fn average(up: u8, left: u8) -> u8 {
    ((u32::from(up) + u32::from(left)) / 2) as u8
}

/// `PredictAverageRest<Bpp>`
fn predict_average_rest<const BPP: usize>(dest: &mut [u8], src: &[u8], last: &[u8]) {
    let row_size = dest.len();
    if row_size <= BPP {
        return;
    }
    let mut left = [0u8; BPP];
    left.copy_from_slice(&dest[..BPP]);
    for ((d, s), u) in dest[BPP..]
        .as_chunks_mut::<BPP>()
        .0
        .iter_mut()
        .zip(src[BPP..].as_chunks::<BPP>().0)
        .zip(last[BPP..].as_chunks::<BPP>().0)
    {
        for c in 0..BPP {
            left[c] = s[c].wrapping_add(average(u[c], left[c]));
        }
        *d = left;
    }
    for i in (row_size - row_size % BPP)..row_size {
        dest[i] = src[i].wrapping_add(average(last[i], dest[i - BPP]));
    }
}

/// `PredictPaethRest<Bpp>`
fn predict_paeth_rest<const BPP: usize>(dest: &mut [u8], src: &[u8], last: &[u8]) {
    let row_size = dest.len();
    if row_size <= BPP {
        return;
    }
    let mut left = [0u8; BPP];
    left.copy_from_slice(&dest[..BPP]);
    let mut upper_left = [0u8; BPP];
    upper_left.copy_from_slice(&last[..BPP]);
    for ((d, s), u) in dest[BPP..]
        .as_chunks_mut::<BPP>()
        .0
        .iter_mut()
        .zip(src[BPP..].as_chunks::<BPP>().0)
        .zip(last[BPP..].as_chunks::<BPP>().0)
    {
        for c in 0..BPP {
            left[c] = s[c].wrapping_add(paeth_predictor(left[c], u[c], upper_left[c]));
        }
        upper_left = *u;
        *d = left;
    }
    for i in (row_size - row_size % BPP)..row_size {
        dest[i] = src[i].wrapping_add(paeth_predictor(dest[i - BPP], last[i], last[i - BPP]));
    }
}

/// `PngPredictor`: undoes the PNG filters of a whole buffer. Each source row
/// is a tag byte and `row_size` bytes; the last row may be cut short.
fn png_predictor(
    colors: i32,
    bits_per_component: i32,
    columns: i32,
    src_span: &[u8],
) -> Option<Vec<u8>> {
    // The C++ passes the two `int`s as `uint32_t`: a negative value becomes a
    // huge one and the pitch calculation overflows.
    let row_size = calculate_pitch8(bits_per_component as u32, colors as u32, columns).unwrap_or(0);
    if row_size == 0 {
        return None;
    }

    let src_row_size = row_size.wrapping_add(1);
    if src_row_size == 0 {
        // Avoid divide by 0.
        return None;
    }
    let row_size = row_size as usize;
    let src_row_size = src_row_size as usize;
    let row_count = src_span.len().checked_add(row_size)? / src_row_size;
    if row_count == 0 {
        return None;
    }

    let last_row_size = src_span.len() % src_row_size;
    // `Fx2DSizeOrDie`: an overflow here cannot happen, the product is less
    // than the size of the source plus one row.
    let mut dest_size = row_size.checked_mul(row_count)?;
    if last_row_size != 0 {
        dest_size -= src_row_size - last_row_size;
    }
    let mut dest_buf = vec![0u8; dest_size];
    let mut remaining_src = src_span;
    let mut dest_offset = 0;
    let mut prev_dest_offset: Option<usize> = None;
    let bytes_per_pixel = ceil_div_i32(colors.wrapping_mul(bits_per_component), 8) as u32;
    for _ in 0..row_count {
        let remaining_row_size = row_size.min(remaining_src.len() - 1);
        let (done, remaining_dest) = dest_buf.split_at_mut(dest_offset);
        let prev_dest = match prev_dest_offset {
            Some(offset) => &done[offset..],
            None => &[][..],
        };
        png_predict_line(
            remaining_dest,
            remaining_src,
            prev_dest,
            remaining_row_size,
            bytes_per_pixel,
        );
        remaining_src = &remaining_src[remaining_row_size + 1..];
        prev_dest_offset = Some(dest_offset);
        dest_offset += remaining_row_size;
    }
    Some(dest_buf)
}

/// `TiffPredictor`: undoes the TIFF predictor of a whole buffer in place.
fn tiff_predictor(colors: i32, bits_per_component: i32, columns: i32, data: &mut [u8]) -> bool {
    let row_size = calculate_pitch8(bits_per_component as u32, colors as u32, columns).unwrap_or(0);
    if row_size == 0 {
        return false;
    }

    for row in data.chunks_mut(row_size as usize) {
        tiff_predict_line(row, bits_per_component, colors, columns);
    }
    true
}

/// `fxcodec::ApplyPredictor`: undoes the predictor `predictor` (the value of
/// `/Predictor`) of a decoded buffer.
///
/// If the predictor's parameters make no sense the data comes back as it is
/// and `bytes_consumed` becomes `FX_INVALID_OFFSET` (`u32::MAX`).
pub fn apply_predictor(
    mut decoded_buf: Vec<u8>,
    predictor: i32,
    colors: i32,
    bits_per_component: i32,
    columns: i32,
    bytes_consumed: u32,
) -> DataAndBytesConsumed {
    match get_predictor(predictor) {
        PredictorType::None => DataAndBytesConsumed::new(decoded_buf, bytes_consumed),
        PredictorType::Png => {
            match png_predictor(colors, bits_per_component, columns, &decoded_buf) {
                Some(result) => DataAndBytesConsumed::new(result, bytes_consumed),
                None => DataAndBytesConsumed::new(decoded_buf, FX_INVALID_OFFSET),
            }
        }
        PredictorType::Tiff => {
            let ret = tiff_predictor(colors, bits_per_component, columns, &mut decoded_buf);
            DataAndBytesConsumed::new(
                decoded_buf,
                if ret {
                    bytes_consumed
                } else {
                    FX_INVALID_OFFSET
                },
            )
        }
    }
}

/// `fxcodec::PngPredictLine`: undoes the PNG filter of one row.
///
/// `src_span` is the row as it is in the stream: the tag byte, then
/// `row_size` filtered bytes. `last_span` is the row above, already unfiltered,
/// or empty for the first row. The result goes to the first `row_size` bytes
/// of `dest_span`.
///
/// The C++ `CHECK`s that all three spans hold `row_size` bytes. Here a row
/// longer than one of them is cut to what fits, and an empty `src_span` does
/// nothing.
pub fn png_predict_line(
    dest_span: &mut [u8],
    src_span: &[u8],
    last_span: &[u8],
    row_size: usize,
    bytes_per_pixel: u32,
) {
    let Some((&tag, src_rest)) = src_span.split_first() else {
        return;
    };
    let mut row_size = row_size.min(src_rest.len()).min(dest_span.len());
    if !last_span.is_empty() {
        row_size = row_size.min(last_span.len());
    }
    let src = &src_rest[..row_size];
    // Size the row views once up front, then hoist the two special cases out
    // of the loops: the first `bytes_per_pixel` bytes of a row, where the left
    // and upper-left neighbors are zero, and the first row of the image, where
    // up and upper-left are zero.
    let dest = &mut dest_span[..row_size];
    let first_row = last_span.is_empty();
    let last = if first_row {
        last_span
    } else {
        &last_span[..row_size]
    };
    let bpp = bytes_per_pixel as usize;
    let lead = bpp.min(row_size);
    match tag {
        1 => {
            // Sub: left neighbor only, so the first row needs no special casing.
            predict_sub_row(dest, src, bpp, lead);
        }
        2 => {
            // Up: previous-row neighbor only, zero on the first row.
            if first_row {
                dest.copy_from_slice(src);
                return;
            }
            for ((d, s), u) in dest.iter_mut().zip(src).zip(last) {
                *d = s.wrapping_add(*u);
            }
        }
        3 => {
            // Average: (left + up) / 2, with the zero cases hoisted.
            if first_row {
                dest[..lead].copy_from_slice(&src[..lead]);
                match bpp {
                    1 => predict_average_first_row_rest::<1>(dest, src),
                    2 => predict_average_first_row_rest::<2>(dest, src),
                    3 => predict_average_first_row_rest::<3>(dest, src),
                    4 => predict_average_first_row_rest::<4>(dest, src),
                    _ => {
                        for i in lead..row_size {
                            dest[i] = src[i].wrapping_add(dest[i - bpp] / 2);
                        }
                    }
                }
                return;
            }
            for ((d, s), u) in dest[..lead].iter_mut().zip(src).zip(last) {
                *d = s.wrapping_add(*u / 2);
            }
            match bpp {
                1 => predict_average_rest::<1>(dest, src, last),
                2 => predict_average_rest::<2>(dest, src, last),
                3 => predict_average_rest::<3>(dest, src, last),
                4 => predict_average_rest::<4>(dest, src, last),
                _ => {
                    for i in lead..row_size {
                        dest[i] = src[i].wrapping_add(average(last[i], dest[i - bpp]));
                    }
                }
            }
        }
        4 => {
            // Paeth. With up == upper_left == 0 (first row) the predictor always
            // selects the left neighbor, so the first row reduces to Sub; with
            // left == upper_left == 0 (lead bytes) it always selects up.
            if first_row {
                predict_sub_row(dest, src, bpp, lead);
                return;
            }
            for ((d, s), u) in dest[..lead].iter_mut().zip(src).zip(last) {
                *d = s.wrapping_add(*u);
            }
            match bpp {
                1 => predict_paeth_rest::<1>(dest, src, last),
                2 => predict_paeth_rest::<2>(dest, src, last),
                3 => predict_paeth_rest::<3>(dest, src, last),
                4 => predict_paeth_rest::<4>(dest, src, last),
                _ => {
                    for i in lead..row_size {
                        dest[i] = src[i].wrapping_add(paeth_predictor(
                            dest[i - bpp],
                            last[i],
                            last[i - bpp],
                        ));
                    }
                }
            }
        }
        _ => {
            dest.copy_from_slice(src);
        }
    }
}

/// `fxcodec::TiffPredictLine`: undoes the TIFF predictor (horizontal
/// differencing) of one row in place.
pub fn tiff_predict_line(dest_span: &mut [u8], bits_per_component: i32, colors: i32, columns: i32) {
    if bits_per_component == 1 {
        let dest_bits = i32::try_from(dest_span.len().saturating_mul(8)).unwrap_or(i32::MAX);
        let row_bits = bits_per_component
            .wrapping_mul(colors)
            .wrapping_mul(columns)
            .min(dest_bits);
        let mut index_pre = 0usize;
        let mut col_pre = 0;
        for i in 1..row_bits {
            let col = i % 8;
            let index = (i / 8) as usize;
            if (((dest_span[index] >> (7 - col)) & 1)
                ^ ((dest_span[index_pre] >> (7 - col_pre)) & 1))
                != 0
            {
                dest_span[index] |= 1 << (7 - col);
            } else {
                dest_span[index] &= !(1 << (7 - col));
            }
            index_pre = index;
            col_pre = col;
        }
        return;
    }
    // A negative value makes the C++ loops, which count in `size_t`, start
    // past the end: nothing is done. Zero (fewer than 8 bits in a pixel) makes
    // each byte add itself.
    let Ok(bytes_per_pixel) = usize::try_from(bits_per_component.wrapping_mul(colors) / 8) else {
        return;
    };
    if bits_per_component == 16 {
        let mut i = bytes_per_pixel;
        while i + 1 < dest_span.len() {
            let mut pixel = (u16::from(dest_span[i - bytes_per_pixel]) << 8)
                | u16::from(dest_span[i - bytes_per_pixel + 1]);
            pixel =
                pixel.wrapping_add((u16::from(dest_span[i]) << 8) | u16::from(dest_span[i + 1]));
            dest_span[i] = (pixel >> 8) as u8;
            dest_span[i + 1] = pixel as u8;
            i += 2;
        }
    } else {
        for i in bytes_per_pixel..dest_span.len() {
            dest_span[i] = dest_span[i].wrapping_add(dest_span[i - bytes_per_pixel]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
        let p = i32::from(a) + i32::from(b) - i32::from(c);
        let pa = (p - i32::from(a)).abs();
        let pb = (p - i32::from(b)).abs();
        let pc = (p - i32::from(c)).abs();
        if pa <= pb && pa <= pc {
            return a;
        }
        if pb <= pc { b } else { c }
    }

    fn reference_png_predict_line(
        dest_span: &mut [u8],
        src_span: &[u8],
        last_span: &[u8],
        row_size: usize,
        bytes_per_pixel: u32,
    ) {
        let tag = src_span[0];
        let src_span = &src_span[1..1 + row_size];
        let dest_span = &mut dest_span[..row_size];
        let last_span = if last_span.is_empty() {
            last_span
        } else {
            &last_span[..row_size]
        };
        let bpp = bytes_per_pixel as usize;
        for i in 0..row_size {
            let left = if i >= bpp { dest_span[i - bpp] } else { 0 };
            let up = if last_span.is_empty() {
                0
            } else {
                last_span[i]
            };
            let upper_left = if i >= bpp && !last_span.is_empty() {
                last_span[i - bpp]
            } else {
                0
            };
            dest_span[i] = match tag {
                1 => src_span[i].wrapping_add(left),
                2 => src_span[i].wrapping_add(up),
                3 => src_span[i].wrapping_add(((u32::from(up) + u32::from(left)) / 2) as u8),
                4 => src_span[i].wrapping_add(reference_paeth_predictor(left, up, upper_left)),
                _ => src_span[i],
            };
        }
    }

    #[test]
    fn png_predict_line_all_tags_and_widths() {
        for tag in 0u8..=5 {
            for bpp in [1u32, 2, 3, 4, 6] {
                for row_size in [1usize, 2, 3, 4, 5, 7, 8, 12, 16, 31, 64, 129] {
                    let mut src = vec![0u8; row_size + 1];
                    let mut last = vec![0u8; row_size];
                    src[0] = tag;
                    for i in 0..row_size {
                        src[i + 1] =
                            ((i * 73 + usize::from(tag) * 19 + bpp as usize * 41) & 0xFF) as u8;
                        last[i] =
                            ((i * 151 + usize::from(tag) * 31 + bpp as usize * 17) & 0xFF) as u8;
                    }

                    // First row (empty last_span).
                    let mut dst_ref_first = vec![0u8; row_size];
                    let mut dst_opt_first = vec![0u8; row_size];
                    reference_png_predict_line(&mut dst_ref_first, &src, &[], row_size, bpp);
                    png_predict_line(&mut dst_opt_first, &src, &[], row_size, bpp);
                    assert_eq!(
                        dst_ref_first, dst_opt_first,
                        "First row mismatch for tag={tag} bpp={bpp} row_size={row_size}"
                    );

                    // Subsequent row (non-empty last_span).
                    let mut dst_ref = vec![0u8; row_size];
                    let mut dst_opt = vec![0u8; row_size];
                    reference_png_predict_line(&mut dst_ref, &src, &last, row_size, bpp);
                    png_predict_line(&mut dst_opt, &src, &last, row_size, bpp);
                    assert_eq!(
                        dst_ref, dst_opt,
                        "Row mismatch for tag={tag} bpp={bpp} row_size={row_size}"
                    );
                }
            }
        }
    }

    // The tests below are not in PDFium; they pin down what the whole-buffer
    // forms do with the ends of a buffer.

    #[test]
    fn paeth_matches_reference() {
        for a in (0..=255u8).step_by(5) {
            for b in (0..=255u8).step_by(7) {
                for c in (0..=255u8).step_by(3) {
                    assert_eq!(paeth_predictor(a, b, c), reference_paeth_predictor(a, b, c));
                }
            }
        }
    }

    #[test]
    fn get_predictor_values() {
        assert_eq!(get_predictor(0), PredictorType::None);
        assert_eq!(get_predictor(1), PredictorType::None);
        assert_eq!(get_predictor(2), PredictorType::Tiff);
        assert_eq!(get_predictor(3), PredictorType::None);
        assert_eq!(get_predictor(9), PredictorType::None);
        assert_eq!(get_predictor(10), PredictorType::Png);
        assert_eq!(get_predictor(15), PredictorType::Png);
        assert_eq!(get_predictor(-1), PredictorType::None);
    }

    #[test]
    fn png_predict_line_short_buffers_do_not_panic() {
        let mut dest = [0u8; 2];
        png_predict_line(&mut dest, &[], &[], 4, 1);
        assert_eq!(dest, [0, 0]);
        png_predict_line(&mut dest, &[1, 5, 5, 5, 5], &[9], 4, 1);
        assert_eq!(dest, [5, 0]);
        png_predict_line(&mut dest, &[1, 5, 5, 5, 5], &[], 4, 0);
        png_predict_line(&mut dest, &[4, 5], &[1, 1], 4, 9);
        assert_eq!(dest[0], 6);
    }

    #[test]
    fn apply_predictor_none() {
        let result = apply_predictor(vec![1, 2, 3], 1, 1, 8, 3, 7);
        assert_eq!(result.data, [1, 2, 3]);
        assert_eq!(result.bytes_consumed, 7);
    }

    #[test]
    fn apply_predictor_png_rows() {
        // Two rows of two RGB pixels: Sub, then Up.
        let src = vec![
            1, 10, 20, 30, 1, 1, 1, // Sub
            2, 1, 2, 3, 4, 5, 6, // Up
        ];
        let result = apply_predictor(src, 12, 3, 8, 2, 14);
        assert_eq!(
            result.data,
            [10, 20, 30, 11, 21, 31, 11, 22, 33, 15, 26, 37]
        );
        assert_eq!(result.bytes_consumed, 14);
    }

    #[test]
    fn apply_predictor_png_truncated_last_row() {
        // The second row has its tag and two of its three bytes.
        let src = vec![0, 1, 2, 3, 2, 10, 10];
        let result = apply_predictor(src, 15, 1, 8, 3, 7);
        assert_eq!(result.data, [1, 2, 3, 11, 12]);
        assert_eq!(result.bytes_consumed, 7);

        // Only the tag of the second row.
        let result = apply_predictor(vec![0, 1, 2, 3, 2], 15, 1, 8, 3, 5);
        assert_eq!(result.data, [1, 2, 3]);

        // Less than one row: still a row.
        let result = apply_predictor(vec![1, 4], 15, 1, 8, 3, 2);
        assert_eq!(result.data, [4]);
    }

    #[test]
    fn apply_predictor_png_bad_parameters() {
        let result = apply_predictor(vec![1, 2, 3], 15, 0, 8, 3, 3);
        assert_eq!(result.data, [1, 2, 3]);
        assert_eq!(result.bytes_consumed, FX_INVALID_OFFSET);

        let result = apply_predictor(vec![1, 2, 3], 15, -1, 8, 3, 3);
        assert_eq!(result.bytes_consumed, FX_INVALID_OFFSET);

        // No data: no rows.
        let result = apply_predictor(Vec::new(), 15, 1, 8, 3, 0);
        assert!(result.data.is_empty());
        assert_eq!(result.bytes_consumed, FX_INVALID_OFFSET);
    }

    #[test]
    fn apply_predictor_tiff() {
        // 8 bits, 3 colours, 2 columns; the last row is short.
        let src = vec![1, 2, 3, 1, 1, 1, 10, 20, 30, 5, 5, 5, 7, 8];
        let result = apply_predictor(src, 2, 3, 8, 2, 14);
        assert_eq!(
            result.data,
            [1, 2, 3, 2, 3, 4, 10, 20, 30, 15, 25, 35, 7, 8]
        );
        assert_eq!(result.bytes_consumed, 14);

        let result = apply_predictor(vec![1, 2], 2, 0, 8, 2, 2);
        assert_eq!(result.data, [1, 2]);
        assert_eq!(result.bytes_consumed, FX_INVALID_OFFSET);
    }

    #[test]
    fn tiff_predict_line_one_bit() {
        // 1 bit per component: each bit is the exclusive or of itself and the
        // decoded bit before it.
        let mut row = [0b1000_0001, 0b1000_0000];
        tiff_predict_line(&mut row, 1, 1, 12);
        assert_eq!(row, [0b1111_1110, 0b1111_0000]);
        // Bits past the row are left alone.
        let mut row = [0b1000_0001, 0b1000_1111];
        tiff_predict_line(&mut row, 1, 1, 10);
        assert_eq!(row, [0b1111_1110, 0b1100_1111]);
    }

    #[test]
    fn tiff_predict_line_sixteen_bits() {
        // One colour, 16 bits: 0x01ff + 0x0001 = 0x0200.
        let mut row = [0x01, 0xff, 0x00, 0x01, 0xff, 0xff, 0x09];
        tiff_predict_line(&mut row, 16, 1, 3);
        assert_eq!(row, [0x01, 0xff, 0x02, 0x00, 0x01, 0xff, 0x09]);
    }

    #[test]
    fn tiff_predict_line_odd_parameters() {
        // Fewer than 8 bits in a pixel: each byte is added to itself.
        let mut row = [1, 2, 200];
        tiff_predict_line(&mut row, 4, 1, 6);
        assert_eq!(row, [2, 4, 144]);
        // Negative: nothing.
        let mut row = [1, 2, 3];
        tiff_predict_line(&mut row, 8, -1, 3);
        assert_eq!(row, [1, 2, 3]);
    }
}
