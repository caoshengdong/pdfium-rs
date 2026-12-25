// Copyright 2015 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_grrd_proc.cpp, jbig2_grrd_proc.h

use crate::arith_decoder::{ArithCtx, ArithDecoder};
use crate::image::{Image, Line};

/// `CJBig2_GRRDProc`: the generic refinement region decoding procedure
/// (6.3).
pub struct GrrdProc<'r> {
    pub grtemplate: bool,
    pub tpgron: bool,
    pub grw: u32,
    pub grh: u32,
    pub grreferencedx: i32,
    pub grreferencedy: i32,
    pub grreference: Option<&'r Image>,
    pub grat: [i8; 4],
}

impl Default for GrrdProc<'_> {
    fn default() -> Self {
        Self::new()
    }
}

/// The reference rows at `h - 1`, `h` and `h + 1`, with or without the
/// vertical offset.
type RowRefs = [Line; 3];

impl<'r> GrrdProc<'r> {
    pub fn new() -> Self {
        Self {
            grtemplate: false,
            tpgron: false,
            grw: 0,
            grh: 0,
            grreferencedx: 0,
            grreferencedy: 0,
            grreference: None,
            grat: [0; 4],
        }
    }

    /// `Decode`: `None` on failure; for a size that is not valid, an image
    /// without data.
    pub fn decode(
        &mut self,
        arith_decoder: &mut ArithDecoder,
        gr_contexts: &mut [ArithCtx],
    ) -> Option<Image> {
        if !Image::is_valid_image_size(self.grw as i32, self.grh as i32) {
            return Some(Image::new(self.grw as i32, self.grh as i32));
        }

        // C++ dereferences GRREFERENCE without a check; a segment that
        // refers to one without an image gets here with none.
        let reference = self.grreference?;
        // Template 0 has 13 context bits, template 1 has 10.
        let needed_contexts = if self.grtemplate { 1 << 10 } else { 1 << 13 };
        if gr_contexts.len() < needed_contexts {
            return None;
        }

        if !self.grtemplate {
            if self.grat == [-1, -1, -1, -1]
                && self.grreferencedx == 0
                && self.grw == reference.width() as u32
            {
                return self.decode_template0_opt(reference, arith_decoder, gr_contexts);
            }
            return self.decode_template0_unopt(reference, arith_decoder, gr_contexts);
        }

        if self.grreferencedx == 0 && self.grw == reference.width() as u32 {
            return self.decode_template1_opt(reference, arith_decoder, gr_contexts);
        }
        self.decode_template1_unopt(reference, arith_decoder, gr_contexts)
    }

    /// `DecodeTemplate0Unopt`
    fn decode_template0_unopt(
        &self,
        reference: &Image,
        arith_decoder: &mut ArithDecoder,
        gr_contexts: &mut [ArithCtx],
    ) -> Option<Image> {
        let mut grreg = Image::new(self.grw as i32, self.grh as i32);
        if !grreg.has_data() {
            return None;
        }

        grreg.fill(false);
        let mut ltp: i32 = 0;
        // `int` arithmetic that C++ leaves undefined on overflow wraps here.
        let neg_dx = self.grreferencedx.wrapping_neg();
        for h in 0..self.grh {
            if self.tpgron {
                if arith_decoder.is_complete() {
                    return None;
                }
                ltp ^= arith_decoder.decode(&mut gr_contexts[0x0010]);
            }
            let row_write = grreg.get_line(h as i32);
            let row_prev = grreg.get_line(h.wrapping_sub(1) as i32);
            let row_refs_dy = self.get_row_refs_dy(reference, h);
            let mut lines = [0u32; 5];
            lines[0] = grreg.get_pixel(1, row_prev) as u32;
            lines[0] |= (grreg.get_pixel(0, row_prev) as u32) << 1;
            lines[1] = 0;
            lines[2] = reference.get_pixel(neg_dx.wrapping_add(1), row_refs_dy[0]) as u32;
            lines[2] |= (reference.get_pixel(neg_dx, row_refs_dy[0]) as u32) << 1;
            lines[3] = reference.get_pixel(neg_dx.wrapping_add(1), row_refs_dy[1]) as u32;
            lines[3] |= (reference.get_pixel(neg_dx, row_refs_dy[1]) as u32) << 1;
            lines[3] |= (reference.get_pixel(neg_dx.wrapping_sub(1), row_refs_dy[1]) as u32) << 2;
            lines[4] = reference.get_pixel(neg_dx.wrapping_add(1), row_refs_dy[2]) as u32;
            lines[4] |= (reference.get_pixel(neg_dx, row_refs_dy[2]) as u32) << 1;
            lines[4] |= (reference.get_pixel(neg_dx.wrapping_sub(1), row_refs_dy[2]) as u32) << 2;
            // `h - GRREFERENCEDY + GRAT[3]` and `h + GRAT[1]` are `uint32_t`
            // sums that wrap around and then become an `int32_t`.
            let row_ref_grat = reference.get_line(
                h.wrapping_sub(self.grreferencedy as u32)
                    .wrapping_add(self.grat[3] as u32) as i32,
            );
            let row_grat = grreg.get_line(h.wrapping_add(self.grat[1] as u32) as i32);
            if ltp == 0 {
                for w in 0..self.grw {
                    let context = self.decode_template0_unopt_calculate_context(
                        reference,
                        &grreg,
                        &lines,
                        w,
                        row_ref_grat,
                        row_grat,
                    );
                    if arith_decoder.is_complete() {
                        return None;
                    }

                    let b_val = arith_decoder.decode(&mut gr_contexts[context as usize]);
                    self.decode_template0_unopt_set_pixel(
                        reference,
                        &mut grreg,
                        &mut lines,
                        w,
                        b_val,
                        &row_refs_dy,
                        row_prev,
                        row_write,
                    );
                }
            } else {
                let row_refs = Self::get_row_refs(reference, h);
                for w in 0..self.grw {
                    let mut b_val = reference.get_pixel(w as i32, row_refs[1]);
                    if !self.tpgron
                        || !Self::typical_prediction(reference, w as i32, b_val, &row_refs)
                    {
                        let context = self.decode_template0_unopt_calculate_context(
                            reference,
                            &grreg,
                            &lines,
                            w,
                            row_ref_grat,
                            row_grat,
                        );
                        if arith_decoder.is_complete() {
                            return None;
                        }

                        b_val = arith_decoder.decode(&mut gr_contexts[context as usize]);
                    }
                    self.decode_template0_unopt_set_pixel(
                        reference,
                        &mut grreg,
                        &mut lines,
                        w,
                        b_val,
                        &row_refs_dy,
                        row_prev,
                        row_write,
                    );
                }
            }
        }
        Some(grreg)
    }

    /// `DecodeTemplate0UnoptCalculateContext`
    fn decode_template0_unopt_calculate_context(
        &self,
        reference: &Image,
        grreg: &Image,
        lines: &[u32; 5],
        w: u32,
        row_ref_grat: Line,
        row_grat: Line,
    ) -> u32 {
        let mut context = lines[4];
        context |= lines[3] << 3;
        context |= lines[2] << 6;
        context |= (reference.get_pixel(
            w.wrapping_sub(self.grreferencedx as u32)
                .wrapping_add(self.grat[2] as u32) as i32,
            row_ref_grat,
        ) as u32)
            << 8;
        context |= lines[1] << 9;
        context |= lines[0] << 10;
        context |=
            (grreg.get_pixel(w.wrapping_add(self.grat[0] as u32) as i32, row_grat) as u32) << 12;
        context
    }

    /// `DecodeTemplate0UnoptSetPixel`
    #[allow(clippy::too_many_arguments)]
    fn decode_template0_unopt_set_pixel(
        &self,
        reference: &Image,
        grreg: &mut Image,
        lines: &mut [u32; 5],
        w: u32,
        b_val: i32,
        row_refs_dy: &RowRefs,
        row_prev: Line,
        row_write: Line,
    ) {
        grreg.set_pixel(w as i32, row_write, b_val);
        let w_dx = w.wrapping_sub(self.grreferencedx as u32).wrapping_add(2) as i32;
        lines[0] = ((lines[0] << 1) | grreg.get_pixel(w as i32 + 2, row_prev) as u32) & 0x03;
        lines[1] = ((lines[1] << 1) | b_val as u32) & 0x01;
        lines[2] = ((lines[2] << 1) | reference.get_pixel(w_dx, row_refs_dy[0]) as u32) & 0x03;
        lines[3] = ((lines[3] << 1) | reference.get_pixel(w_dx, row_refs_dy[1]) as u32) & 0x07;
        lines[4] = ((lines[4] << 1) | reference.get_pixel(w_dx, row_refs_dy[2]) as u32) & 0x07;
    }

    /// `DecodeTemplate0Opt`
    fn decode_template0_opt(
        &mut self,
        reference: &Image,
        arith_decoder: &mut ArithDecoder,
        gr_contexts: &mut [ArithCtx],
    ) -> Option<Image> {
        if !reference.has_data() {
            return None;
        }

        let i_grw = self.grw as i32;
        let i_grh = self.grh as i32;
        let mut grreg = Image::new(i_grw, i_grh);
        if !grreg.has_data() {
            return None;
        }

        let mut ltp: i32 = 0;
        let grwr = reference.width();
        let grhr = reference.height();
        if self.grreferencedy < -grhr + 1 || self.grreferencedy > grhr - 1 {
            self.grreferencedy = 0;
        }
        let stride = grreg.stride() as usize;
        for h in 0..i_grh {
            if self.tpgron {
                if arith_decoder.is_complete() {
                    return None;
                }
                ltp ^= arith_decoder.decode(&mut gr_contexts[0x0010]);
            }
            let is_first_line = h == 0;
            // The row above ends where the row to write starts.
            let (above, current) = grreg.span_mut().split_at_mut(h as usize * stride);
            let row_write = current.get_mut(..stride)?;
            let mut row_prev: &[u8] = &[];
            let mut line1: u32 = 0;
            if !is_first_line {
                row_prev = above.get((h as usize - 1) * stride..)?;
                line1 = u32::from(*row_prev.first()?) << 4;
            }
            let reference_h = h - self.grreferencedy;
            let mut row_refs_dy: [&[u8]; 3] = [&[], &[], &[]];
            let mut refs = [0u32; 3];
            if reference_h > 0 && reference_h < grhr + 1 {
                row_refs_dy[0] = reference.line_span(reference.get_line(reference_h - 1));
                refs[0] = u32::from(*row_refs_dy[0].first()?);
            }
            if reference_h > -1 && reference_h < grhr {
                row_refs_dy[1] = reference.line_span(reference.get_line(reference_h));
                refs[1] = u32::from(*row_refs_dy[1].first()?);
            }
            if reference_h > -2 && reference_h < grhr - 1 {
                row_refs_dy[2] = reference.line_span(reference.get_line(reference_h + 1));
                refs[2] = u32::from(*row_refs_dy[2].first()?);
            }
            if ltp == 0 {
                let mut context = (line1 & 0x1c00)
                    | (refs[0] & 0x01c0)
                    | ((refs[1] >> 3) & 0x0038)
                    | ((refs[2] >> 6) & 0x0007);
                let mut w: i32 = 0;
                while w < i_grw {
                    let n_bits = if i_grw - w > 8 { 8 } else { i_grw - w };
                    let byte_index = (w / 8) as usize;
                    if !is_first_line {
                        line1 <<= 8;
                        if w + 8 < i_grw {
                            line1 |= u32::from(*row_prev.get(byte_index + 1)?) << 4;
                        }
                    }
                    if h > grhr + self.grreferencedy + 1 {
                        refs = [0; 3];
                    } else {
                        let next_w_in_bounds = w + 8 < grwr;
                        for (row_ref_dy, r) in row_refs_dy.iter().zip(refs.iter_mut()) {
                            if !row_ref_dy.is_empty() {
                                *r <<= 8;
                                if next_w_in_bounds {
                                    *r |= u32::from(*row_ref_dy.get(byte_index + 1)?);
                                }
                            }
                        }
                    }
                    let mut c_val: u8 = 0;
                    for k in 0..n_bits as u32 {
                        let b_val = arith_decoder.decode(&mut gr_contexts[context as usize]) as u32;
                        c_val |= (b_val as u8) << (7 - k);
                        context = ((context & 0x0cdb) << 1)
                            | (b_val << 9)
                            | ((line1 >> (7 - k)) & 0x0400)
                            | ((refs[0] >> (7 - k)) & 0x0040)
                            | ((refs[1] >> (10 - k)) & 0x0008)
                            | ((refs[2] >> (13 - k)) & 0x0001);
                    }
                    *row_write.get_mut(byte_index)? = c_val;
                    w += 8;
                }
            } else {
                let row_refs = Self::get_row_refs(reference, h as u32);
                let mut context = (line1 & 0x1c00)
                    | (refs[0] & 0x01c0)
                    | ((refs[1] >> 3) & 0x0038)
                    | ((refs[2] >> 6) & 0x0007);
                let mut w: i32 = 0;
                while w < i_grw {
                    let n_bits = if i_grw - w > 8 { 8 } else { i_grw - w };
                    let byte_index = (w / 8) as usize;
                    if !is_first_line {
                        line1 <<= 8;
                        if w + 8 < i_grw {
                            line1 |= u32::from(*row_prev.get(byte_index + 1)?) << 4;
                        }
                    }
                    let next_w_in_bounds = w + 8 < grwr;
                    for (row_ref_dy, r) in row_refs_dy.iter().zip(refs.iter_mut()) {
                        if !row_ref_dy.is_empty() {
                            *r <<= 8;
                            if next_w_in_bounds {
                                *r |= u32::from(*row_ref_dy.get(byte_index + 1)?);
                            }
                        }
                    }
                    let mut c_val: u8 = 0;
                    for k in 0..n_bits as u32 {
                        let mut b_val = reference.get_pixel(w + k as i32, row_refs[1]);
                        if !self.tpgron
                            || !Self::typical_prediction(reference, w + k as i32, b_val, &row_refs)
                        {
                            if arith_decoder.is_complete() {
                                return None;
                            }
                            b_val = arith_decoder.decode(&mut gr_contexts[context as usize]);
                        }
                        let b_val = b_val as u32;
                        c_val |= (b_val as u8) << (7 - k);
                        context = ((context & 0x0cdb) << 1)
                            | (b_val << 9)
                            | ((line1 >> (7 - k)) & 0x0400)
                            | ((refs[0] >> (7 - k)) & 0x0040)
                            | ((refs[1] >> (10 - k)) & 0x0008)
                            | ((refs[2] >> (13 - k)) & 0x0001);
                    }
                    *row_write.get_mut(byte_index)? = c_val;
                    w += 8;
                }
            }
        }
        Some(grreg)
    }

    /// `DecodeTemplate1Unopt`
    fn decode_template1_unopt(
        &self,
        reference: &Image,
        arith_decoder: &mut ArithDecoder,
        gr_contexts: &mut [ArithCtx],
    ) -> Option<Image> {
        let mut grreg = Image::new(self.grw as i32, self.grh as i32);
        if !grreg.has_data() {
            return None;
        }

        grreg.fill(false);
        let mut ltp: i32 = 0;
        let neg_dx = self.grreferencedx.wrapping_neg();
        for h in 0..self.grh {
            if self.tpgron {
                if arith_decoder.is_complete() {
                    return None;
                }
                ltp ^= arith_decoder.decode(&mut gr_contexts[0x0008]);
            }
            let row_write = grreg.get_line(h as i32);
            let row_prev = grreg.get_line(h.wrapping_sub(1) as i32);
            let row_refs_dy = self.get_row_refs_dy(reference, h);
            let mut lines = [0u32; 5];
            lines[0] = grreg.get_pixel(1, row_prev) as u32;
            lines[0] |= (grreg.get_pixel(0, row_prev) as u32) << 1;
            lines[0] |= (grreg.get_pixel(-1, row_prev) as u32) << 2;
            lines[1] = 0;
            lines[2] = reference.get_pixel(neg_dx, row_refs_dy[0]) as u32;
            lines[3] = reference.get_pixel(neg_dx.wrapping_add(1), row_refs_dy[1]) as u32;
            lines[3] |= (reference.get_pixel(neg_dx, row_refs_dy[1]) as u32) << 1;
            lines[3] |= (reference.get_pixel(neg_dx.wrapping_sub(1), row_refs_dy[1]) as u32) << 2;
            lines[4] = reference.get_pixel(neg_dx.wrapping_add(1), row_refs_dy[2]) as u32;
            lines[4] |= (reference.get_pixel(neg_dx, row_refs_dy[2]) as u32) << 1;
            let row_refs = if ltp == 0 {
                [Line::EMPTY; 3]
            } else {
                Self::get_row_refs(reference, h)
            };
            for w in 0..self.grw {
                // With LTP set, a pixel that typical prediction settles
                // takes the value of the reference; any other is decoded,
                // as every pixel is without LTP.
                let mut b_val = 0;
                let mut decode = true;
                if ltp != 0 {
                    b_val = reference.get_pixel(w as i32, row_refs[1]);
                    decode = !self.tpgron
                        || !Self::typical_prediction(reference, w as i32, b_val, &row_refs);
                }
                if decode {
                    let mut context = lines[4];
                    context |= lines[3] << 2;
                    context |= lines[2] << 5;
                    context |= lines[1] << 6;
                    context |= lines[0] << 7;
                    if arith_decoder.is_complete() {
                        return None;
                    }

                    b_val = arith_decoder.decode(&mut gr_contexts[context as usize]);
                }
                grreg.set_pixel(w as i32, row_write, b_val);
                let w_dx = w.wrapping_sub(self.grreferencedx as u32).wrapping_add(1) as i32;
                lines[0] =
                    ((lines[0] << 1) | grreg.get_pixel(w as i32 + 2, row_prev) as u32) & 0x07;
                lines[1] = ((lines[1] << 1) | b_val as u32) & 0x01;
                lines[2] =
                    ((lines[2] << 1) | reference.get_pixel(w_dx, row_refs_dy[0]) as u32) & 0x01;
                lines[3] = ((lines[3] << 1)
                    | reference.get_pixel(w_dx.wrapping_add(1), row_refs_dy[1]) as u32)
                    & 0x07;
                lines[4] = ((lines[4] << 1)
                    | reference.get_pixel(w_dx.wrapping_add(1), row_refs_dy[2]) as u32)
                    & 0x03;
            }
        }
        Some(grreg)
    }

    /// `DecodeTemplate1Opt`
    fn decode_template1_opt(
        &mut self,
        reference: &Image,
        arith_decoder: &mut ArithDecoder,
        gr_contexts: &mut [ArithCtx],
    ) -> Option<Image> {
        if !reference.has_data() {
            return None;
        }

        let i_grw = self.grw as i32;
        let i_grh = self.grh as i32;
        let mut grreg = Image::new(i_grw, i_grh);
        if !grreg.has_data() {
            return None;
        }

        let mut ltp: i32 = 0;
        let grwr = reference.width();
        let grhr = reference.height();
        if self.grreferencedy < -grhr + 1 || self.grreferencedy > grhr - 1 {
            self.grreferencedy = 0;
        }
        let stride = grreg.stride() as usize;
        for h in 0..i_grh {
            if self.tpgron {
                if arith_decoder.is_complete() {
                    return None;
                }
                ltp ^= arith_decoder.decode(&mut gr_contexts[0x0008]);
            }
            let is_first_line = h == 0;
            // The row above ends where the row to write starts.
            let (above, current) = grreg.span_mut().split_at_mut(h as usize * stride);
            let row_write = current.get_mut(..stride)?;
            let mut row_prev: &[u8] = &[];
            let mut line1: u32 = 0;
            if !is_first_line {
                row_prev = above.get((h as usize - 1) * stride..)?;
                line1 = u32::from(*row_prev.first()?) << 1;
            }
            let reference_h = h - self.grreferencedy;
            let mut row_refs_dy: [&[u8]; 3] = [&[], &[], &[]];
            let mut refs = [0u32; 3];
            if reference_h > 0 && reference_h < grhr + 1 {
                row_refs_dy[0] = reference.line_span(reference.get_line(reference_h - 1));
                refs[0] = u32::from(*row_refs_dy[0].first()?);
            }
            if reference_h > -1 && reference_h < grhr {
                row_refs_dy[1] = reference.line_span(reference.get_line(reference_h));
                refs[1] = u32::from(*row_refs_dy[1].first()?);
            }
            if reference_h > -2 && reference_h < grhr - 1 {
                row_refs_dy[2] = reference.line_span(reference.get_line(reference_h + 1));
                refs[2] = u32::from(*row_refs_dy[2].first()?);
            }
            let row_refs = if ltp == 0 {
                [Line::EMPTY; 3]
            } else {
                Self::get_row_refs(reference, h as u32)
            };
            let mut context = (line1 & 0x0380)
                | ((refs[0] >> 2) & 0x0020)
                | ((refs[1] >> 4) & 0x001c)
                | ((refs[2] >> 6) & 0x0003);
            let mut w: i32 = 0;
            while w < i_grw {
                let n_bits = if i_grw - w > 8 { 8 } else { i_grw - w };
                let byte_index = (w / 8) as usize;
                if !is_first_line {
                    line1 <<= 8;
                    if w + 8 < i_grw {
                        line1 |= u32::from(*row_prev.get(byte_index + 1)?) << 1;
                    }
                }
                let next_w_in_bounds = w + 8 < grwr;
                for (row_ref_dy, r) in row_refs_dy.iter().zip(refs.iter_mut()) {
                    if !row_ref_dy.is_empty() {
                        *r <<= 8;
                        if next_w_in_bounds {
                            *r |= u32::from(*row_ref_dy.get(byte_index + 1)?);
                        }
                    }
                }
                let mut c_val: u8 = 0;
                for k in 0..n_bits as u32 {
                    // Without LTP every pixel is decoded, and the C++ loop
                    // of that case does not ask whether the data has run
                    // out. With LTP a pixel that typical prediction settles
                    // takes the value of the reference.
                    let b_val = if ltp == 0 {
                        arith_decoder.decode(&mut gr_contexts[context as usize])
                    } else {
                        let predicted = reference.get_pixel(w + k as i32, row_refs[1]);
                        if !self.tpgron
                            || !Self::typical_prediction(
                                reference,
                                w + k as i32,
                                predicted,
                                &row_refs,
                            )
                        {
                            if arith_decoder.is_complete() {
                                return None;
                            }
                            arith_decoder.decode(&mut gr_contexts[context as usize])
                        } else {
                            predicted
                        }
                    } as u32;
                    c_val |= (b_val as u8) << (7 - k);
                    context = ((context & 0x018d) << 1)
                        | (b_val << 6)
                        | ((line1 >> (7 - k)) & 0x0080)
                        | ((refs[0] >> (9 - k)) & 0x0020)
                        | ((refs[1] >> (11 - k)) & 0x0004)
                        | ((refs[2] >> (13 - k)) & 0x0001);
                }
                *row_write.get_mut(byte_index)? = c_val;
                w += 8;
            }
        }
        Some(grreg)
    }

    /// `GetRowRefs`
    fn get_row_refs(reference: &Image, h: u32) -> RowRefs {
        [
            reference.get_line(h.wrapping_sub(1) as i32),
            reference.get_line(h as i32),
            reference.get_line(h.wrapping_add(1) as i32),
        ]
    }

    /// `GetRowRefsDy`
    fn get_row_refs_dy(&self, reference: &Image, h: u32) -> RowRefs {
        // `h - GRREFERENCEDY - 1` and its like are `uint32_t` in C++.
        let base = h.wrapping_sub(self.grreferencedy as u32);
        [
            reference.get_line(base.wrapping_sub(1) as i32),
            reference.get_line(base as i32),
            reference.get_line(base.wrapping_add(1) as i32),
        ]
    }

    /// `TypicalPrediction`: whether the pixel at `x` and its eight
    /// neighbours in the reference all have the value `val`.
    fn typical_prediction(reference: &Image, x: i32, val: i32, row_refs: &RowRefs) -> bool {
        (val == reference.get_pixel(x.wrapping_sub(1), row_refs[0]))
            && (val == reference.get_pixel(x, row_refs[0]))
            && (val == reference.get_pixel(x.wrapping_add(1), row_refs[0]))
            && (val == reference.get_pixel(x.wrapping_sub(1), row_refs[1]))
            && (val == reference.get_pixel(x.wrapping_add(1), row_refs[1]))
            && (val == reference.get_pixel(x.wrapping_sub(1), row_refs[2]))
            && (val == reference.get_pixel(x, row_refs[2]))
            && (val == reference.get_pixel(x.wrapping_add(1), row_refs[2]))
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file. These decode what the encoder
    // of the test support makes, which follows T.88.
    use super::*;
    use crate::bit_stream::BitStream;
    use crate::image::ComposeOp;
    use crate::test_support::{Rng, encode_refinement_region, pixel, test_image};

    const SIZES: [(i32, i32); 8] = [
        (1, 1),
        (7, 5),
        (8, 8),
        (9, 3),
        (16, 4),
        (33, 10),
        (64, 20),
        (100, 31),
    ];
    const NOMINAL_AT: [i8; 4] = [-1, -1, -1, -1];

    fn decode(
        data: &[u8],
        (w, h): (i32, i32),
        reference: &Image,
        (dx, dy): (i32, i32),
        template: bool,
        at: &[i8; 4],
        tpgron: bool,
    ) -> Option<Image> {
        let mut stream = BitStream::new(data, 0);
        let mut arith_decoder = ArithDecoder::new(&mut stream);
        let mut gr_contexts = vec![ArithCtx::new(); 1 << 13];
        let mut grrd = GrrdProc::new();
        grrd.grw = w as u32;
        grrd.grh = h as u32;
        grrd.grtemplate = template;
        grrd.tpgron = tpgron;
        grrd.grreference = Some(reference);
        grrd.grreferencedx = dx;
        grrd.grreferencedy = dy;
        grrd.grat = *at;
        grrd.decode(&mut arith_decoder, &mut gr_contexts)
    }

    #[track_caller]
    fn assert_same(a: &Image, b: &Image) {
        assert_eq!((a.width(), a.height()), (b.width(), b.height()));
        for y in 0..a.height() {
            for x in 0..a.width() {
                assert_eq!(pixel(a, x, y), pixel(b, x, y), "at {x} {y}");
            }
        }
    }

    /// An image like `reference`, moved by (`dx`, `dy`), with a few pixels
    /// changed and whole areas left alone.
    fn refined(reference: &Image, (w, h): (i32, i32), (dx, dy): (i32, i32), seed: u64) -> Image {
        let mut rng = Rng::new(seed);
        let mut image = Image::new(w, h);
        for y in 0..h {
            let line = image.get_line(y);
            for x in 0..w {
                let flip = x < w / 2 + 2 && rng.below(9) == 0;
                let v = pixel(reference, x - dx, y - dy) ^ u32::from(flip);
                image.set_pixel(x, line, v as i32);
            }
        }
        image
    }

    #[test]
    fn round_trip_every_template() {
        let mut count = 0;
        for template in [false, true] {
            for (n, &(w, h)) in SIZES.iter().enumerate() {
                // The optimized decoders run when the reference is as wide
                // as the region and is not moved sideways.
                type Case = ((i32, i32), (i32, i32), [i8; 4], bool);
                let cases: [Case; 9] = [
                    ((w, h), (0, 0), NOMINAL_AT, false),
                    ((w, h), (0, 0), NOMINAL_AT, true),
                    ((w, h), (0, 1), NOMINAL_AT, false),
                    ((w, h + 3), (0, -2), NOMINAL_AT, false),
                    ((w, h), (0, 0), [-2, -1, 1, -2], false),
                    ((w, h), (0, 0), [-3, 0, 2, 1], true),
                    ((w + 5, h + 2), (0, 0), NOMINAL_AT, true),
                    ((w + 2, h), (2, -1), NOMINAL_AT, false),
                    ((w, h), (-1, 3), [1, -1, -1, -1], false),
                ];
                for (reference_size, offset, at, tpgron) in cases {
                    // Template 1 has no adaptive pixels.
                    if template && at != NOMINAL_AT {
                        continue;
                    }
                    let mut reference = test_image(reference_size.0, reference_size.1, n as u64);
                    if tpgron && h > 6 {
                        // Something for typical prediction to predict.
                        for y in 0..h / 2 {
                            let line = reference.get_line(y);
                            for x in w / 2..reference_size.0 {
                                reference.set_pixel(x, line, 1);
                            }
                        }
                    }
                    let image = refined(&reference, (w, h), offset, 40 + n as u64);
                    let data =
                        encode_refinement_region(&image, &reference, offset, template, &at, tpgron);
                    let decoded = decode(&data, (w, h), &reference, offset, template, &at, tpgron);
                    assert_same(&image, &decoded.expect("an image"));
                    count += 1;
                }
            }
        }
        assert_eq!(count, 8 * 9 + 8 * 6);
    }

    #[test]
    fn optimized_and_unoptimized_agree() {
        // Any data decodes to something. A reference that is wider than the
        // region, by columns of zeros, takes the unoptimized decoder, which
        // must see the same pixels in the same data.
        let mut rng = Rng::new(31);
        let mut count = 0;
        for template in [false, true] {
            for tpgron in [false, true] {
                for &(w, h) in &SIZES {
                    for dy in [0, 1, -2] {
                        // The optimized decoders take an offset that moves
                        // the reference out of the region altogether as no
                        // offset; the others do not.
                        if dy <= -h || dy >= h {
                            count += 1;
                            continue;
                        }
                        let mut data = rng.bytes((w * h) as usize / 4 + 64);
                        // No markers, so that the data does not end early.
                        for byte in &mut data {
                            if *byte == 0xff {
                                *byte = 0x7f;
                            }
                        }
                        let reference = test_image(w, h, u64::from(rng.next_u32()));
                        let mut wide_reference = Image::new(w + 40, h);
                        wide_reference.compose_from(0, 0, &reference, ComposeOp::Replace);
                        let optimized = decode(
                            &data,
                            (w, h),
                            &reference,
                            (0, dy),
                            template,
                            &NOMINAL_AT,
                            tpgron,
                        );
                        let unoptimized = decode(
                            &data,
                            (w, h),
                            &wide_reference,
                            (0, dy),
                            template,
                            &NOMINAL_AT,
                            tpgron,
                        );
                        assert_same(
                            &optimized.expect("an image"),
                            &unoptimized.expect("an image"),
                        );
                        count += 1;
                    }
                }
            }
        }
        assert_eq!(count, 2 * 2 * 8 * 3);
    }

    #[test]
    fn bad_input() {
        let reference = test_image(20, 20, 1);
        // No reference at all, which C++ does not survive.
        let mut stream = BitStream::new(&[1, 2, 3], 0);
        let mut arith_decoder = ArithDecoder::new(&mut stream);
        let mut gr_contexts = vec![ArithCtx::new(); 1 << 13];
        let mut grrd = GrrdProc::new();
        grrd.grw = 20;
        grrd.grh = 20;
        assert!(grrd.decode(&mut arith_decoder, &mut gr_contexts).is_none());
        // A size that is not valid gives an image without data.
        grrd.grw = 0;
        assert!(
            grrd.decode(&mut arith_decoder, &mut gr_contexts)
                .is_some_and(|image| !image.has_data())
        );
        // Data that ends early, and offsets and AT pixels at their extremes.
        for template in [false, true] {
            for tpgron in [false, true] {
                assert!(
                    decode(
                        &[],
                        (20, 20),
                        &reference,
                        (5, 0),
                        template,
                        &NOMINAL_AT,
                        tpgron
                    )
                    .is_none()
                );
                for offset in [
                    (i32::MAX, i32::MIN),
                    (i32::MIN, i32::MAX),
                    (0, i32::MIN),
                    (0, 70000),
                ] {
                    for at in [[-128, -128, 127, 127], [127, 127, -128, -128], NOMINAL_AT] {
                        let data = [0x5a; 400];
                        let _ = decode(&data, (20, 20), &reference, offset, template, &at, tpgron);
                    }
                }
            }
        }
    }
}
