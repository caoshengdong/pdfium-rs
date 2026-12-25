// Copyright 2015 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_htrd_proc.cpp, jbig2_htrd_proc.h

use std::rc::Rc;

use crate::arith_decoder::{ArithCtx, ArithDecoder};
use crate::bit_stream::BitStream;
use crate::deps::FxCodecStatus;
use crate::grd_proc::{GrdProc, ProgressiveArithDecodeState};
use crate::image::{ComposeOp, Image};
use crate::pattern_dict::PatternDict;

/// `CJBig2_HTRDProc`: the halftone region decoding procedure (6.6).
pub struct HtrdProc {
    pub hbw: u32,
    pub hbh: u32,
    pub hmmr: bool,
    pub htemplate: u8,
    pub hnumpats: u32,
    /// `HPATS`: the patterns of the dictionary the region refers to.
    pub hpats: Option<Rc<PatternDict>>,
    pub hdefpixel: bool,
    pub hcombop: ComposeOp,
    pub henableskip: bool,
    pub hgw: u32,
    pub hgh: u32,
    pub hgx: i32,
    pub hgy: i32,
    pub hrx: u16,
    pub hry: u16,
    pub hpw: u8,
    pub hph: u8,
}

impl Default for HtrdProc {
    fn default() -> Self {
        Self::new()
    }
}

impl HtrdProc {
    pub fn new() -> Self {
        Self {
            hbw: 0,
            hbh: 0,
            hmmr: false,
            htemplate: 0,
            hnumpats: 0,
            hpats: None,
            hdefpixel: false,
            hcombop: ComposeOp::Or,
            henableskip: false,
            hgw: 0,
            hgh: 0,
            hgx: 0,
            hgy: 0,
            hrx: 0,
            hry: 0,
            hpw: 0,
            hph: 0,
        }
    }

    /// The number of bit planes of the gray-scale image: the HBPP loop of
    /// `DecodeArith` and `DecodeMMR`, cut to a `uint8_t` as C++ does.
    fn gsbpp(&self) -> u8 {
        let mut hbpp: u32 = 1;
        // HNUMPATS is at most 65536, so the shift stays far below 32.
        while hbpp < 32 && (1u32 << hbpp) < self.hnumpats {
            hbpp += 1;
        }
        hbpp as u8
    }

    /// `DecodeArith`
    pub fn decode_arith(
        &mut self,
        arith_decoder: &mut ArithDecoder,
        gb_contexts: &mut [ArithCtx],
    ) -> Option<Image> {
        let mut hskip: Option<Image> = None;
        if self.henableskip {
            let mut skip = Image::new(self.hgw as i32, self.hgh as i32);
            for mg in 0..self.hgh {
                let row_write = skip.get_line(mg as i32);
                // See comment in the inner-loop below re: casting.
                let row_x = i64::from(self.hgx) + i64::from(mg) * i64::from(self.hry);
                let row_y = i64::from(self.hgy) + i64::from(mg) * i64::from(self.hrx);
                for ng in 0..self.hgw {
                    // The `>> 8` is an arithmetic shift per spec.  Cast mg, ng to int,
                    // else implicit conversions would evaluate it as unsigned shift.
                    // HGX / HGY are 32 bit, HRX / HRY 16, mg / ng 32.
                    // The result after >> 8 fits in about 42 bit; int64_t suffices.
                    let x = (row_x + i64::from(ng) * i64::from(self.hrx)) >> 8;
                    let y = (row_y - i64::from(ng) * i64::from(self.hry)) >> 8;
                    let out_of_bounds = (x + i64::from(self.hpw) <= 0)
                        | (x >= i64::from(self.hbw as i32))
                        | (y + i64::from(self.hph) <= 0)
                        | (y >= i64::from(self.hbh as i32));
                    skip.set_pixel(ng as i32, row_write, i32::from(out_of_bounds));
                }
            }
            hskip = Some(skip);
        }

        let mut grd = GrdProc::new();
        grd.mmr = self.hmmr;
        grd.gbw = self.hgw;
        grd.gbh = self.hgh;
        grd.gbtemplate = self.htemplate;
        grd.tpgdon = false;
        grd.useskip = self.henableskip;
        grd.skip = hskip.as_ref();
        if self.htemplate <= 1 {
            grd.gbat[0] = 3;
        } else {
            grd.gbat[0] = 2;
        }
        grd.gbat[1] = -1;
        if grd.gbtemplate == 0 {
            grd.gbat[2] = -3;
            grd.gbat[3] = -1;
            grd.gbat[4] = 2;
            grd.gbat[5] = -2;
            grd.gbat[6] = -2;
            grd.gbat[7] = -2;
        }

        let gsbpp = self.gsbpp();
        let mut gsplanes: Vec<Option<Image>> = (0..gsbpp).map(|_| None).collect();
        for i in (0..gsbpp as usize).rev() {
            let mut image: Option<Image> = None;
            {
                let mut state = ProgressiveArithDecodeState {
                    image: &mut image,
                    arith_decoder: &mut *arith_decoder,
                    gb_contexts: &mut *gb_contexts,
                };
                let mut status = grd.start_decode_arith(&mut state);
                while status == FxCodecStatus::DecodeToBeContinued {
                    status = grd.continue_decode(&mut state);
                }
            }
            grd.finish_decode();
            let mut image = image?;

            if i < gsbpp as usize - 1
                && let Some(Some(above)) = gsplanes.get(i + 1)
            {
                image.compose_from(0, 0, above, ComposeOp::Xor);
            }
            gsplanes[i] = Some(image);
        }
        self.decode_image(&gsplanes)
    }

    /// `DecodeMMR`
    pub fn decode_mmr(&mut self, stream: &mut BitStream) -> Option<Image> {
        let mut grd = GrdProc::new();
        grd.mmr = self.hmmr;
        grd.gbw = self.hgw;
        grd.gbh = self.hgh;

        let gsbpp = self.gsbpp() as usize;
        let mut gsplanes: Vec<Option<Image>> = (0..gsbpp).map(|_| None).collect();
        grd.start_decode_mmr(&mut gsplanes[gsbpp - 1], stream);
        gsplanes[gsbpp - 1].as_ref()?;

        stream.align_byte();
        stream.add_offset(3);
        for j in (0..gsbpp - 1).rev() {
            let mut image: Option<Image> = None;
            grd.start_decode_mmr(&mut image, stream);
            let mut image = image?;

            stream.align_byte();
            stream.add_offset(3);
            if let Some(Some(above)) = gsplanes.get(j + 1) {
                image.compose_from(0, 0, above, ComposeOp::Xor);
            }
            gsplanes[j] = Some(image);
        }
        self.decode_image(&gsplanes)
    }

    /// `DecodeImage`: draws the pattern that each value of the gray-scale
    /// image selects at its place on the halftone grid.
    fn decode_image(&self, gsplanes: &[Option<Image>]) -> Option<Image> {
        let mut htreg = Image::new(self.hbw as i32, self.hbh as i32);
        if !htreg.has_data() {
            return None;
        }

        // Every plane was decoded before this is called, and the caller has
        // checked that the dictionary has HNUMPATS patterns, at least one.
        let planes: Vec<&Image> = gsplanes.iter().flatten().collect();
        if planes.len() != gsplanes.len() {
            return None;
        }
        let hpats = &self.hpats.as_ref()?.hdpats;
        if self.hnumpats == 0 {
            return None;
        }

        htreg.fill(self.hdefpixel);
        for mg in 0..self.hgh {
            let rows: Vec<_> = planes
                .iter()
                .map(|plane| plane.get_line(mg as i32))
                .collect();
            // See comment in the inner-loop below re: casting.
            let row_x = i64::from(self.hgx) + i64::from(mg) * i64::from(self.hry);
            let row_y = i64::from(self.hgy) + i64::from(mg) * i64::from(self.hrx);
            for ng in 0..self.hgw {
                let mut gsval: u32 = 0;
                for (i, (plane, row)) in planes.iter().zip(rows.iter()).enumerate() {
                    gsval |= (plane.get_pixel(ng as i32, *row) as u32) << i;
                }
                let pat_index = gsval.min(self.hnumpats - 1);
                // The `>> 8` is an arithmetic shift per spec.  Cast mg, ng to int,
                // else implicit conversions would evaluate it as unsigned shift.
                // HGX / HGY are 32 bit, HRX / HRY 16, mg / ng 32.
                // The result after >> 8 fits in about 42 bit; int64_t suffices.
                let x = (row_x + i64::from(ng) * i64::from(self.hrx)) >> 8;
                let y = (row_y - i64::from(ng) * i64::from(self.hry)) >> 8;
                hpats
                    .get(pat_index as usize)?
                    .compose_to(&mut htreg, x, y, self.hcombop);
            }
        }
        Some(htreg)
    }
}
