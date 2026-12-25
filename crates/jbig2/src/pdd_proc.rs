// Copyright 2015 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_pdd_proc.cpp, jbig2_pdd_proc.h

use crate::arith_decoder::{ArithCtx, ArithDecoder};
use crate::bit_stream::BitStream;
use crate::define::JBIG2_MAX_IMAGE_SIZE;
use crate::deps::FxCodecStatus;
use crate::grd_proc::{GrdProc, ProgressiveArithDecodeState};
use crate::image::Image;
use crate::pattern_dict::PatternDict;

/// `CJBig2_PDDProc`: the pattern dictionary decoding procedure (6.7).
#[derive(Debug, Default)]
pub struct PddProc {
    pub hdmmr: bool,
    pub hdpw: u8,
    pub hdph: u8,
    pub graymax: u32,
    pub hdtemplate: u8,
}

impl PddProc {
    pub fn new() -> Self {
        Self::default()
    }

    /// `DecodeArith`
    pub fn decode_arith(
        &mut self,
        arith_decoder: &mut ArithDecoder,
        gb_contexts: &mut [ArithCtx],
    ) -> Option<Box<PatternDict>> {
        let mut grd = self.create_grd_proc()?;

        grd.gbtemplate = self.hdtemplate;
        grd.tpgdon = false;
        grd.useskip = false;
        // `-1 * HDPW` as an `int8_t`: wraps for a pattern wider than 128.
        grd.gbat[0] = (-i32::from(self.hdpw)) as i8;
        grd.gbat[1] = 0;
        if grd.gbtemplate == 0 {
            grd.gbat[2] = -3;
            grd.gbat[3] = -1;
            grd.gbat[4] = 2;
            grd.gbat[5] = -2;
            grd.gbat[6] = -2;
            grd.gbat[7] = -2;
        }
        let mut bhdc: Option<Image> = None;
        {
            let mut state = ProgressiveArithDecodeState {
                image: &mut bhdc,
                arith_decoder,
                gb_contexts,
            };
            let mut status = grd.start_decode_arith(&mut state);
            while status == FxCodecStatus::DecodeToBeContinued {
                status = grd.continue_decode(&mut state);
            }
        }
        grd.finish_decode();
        Some(self.make_dict(&bhdc?))
    }

    /// `DecodeMMR`
    pub fn decode_mmr(&mut self, stream: &mut BitStream) -> Option<Box<PatternDict>> {
        let mut grd = self.create_grd_proc()?;

        let mut bhdc: Option<Image> = None;
        grd.start_decode_mmr(&mut bhdc, stream);
        Some(self.make_dict(&bhdc?))
    }

    /// The end of both decoders: cuts the collective bitmap into GRAYMAX + 1
    /// patterns.
    fn make_dict(&self, bhdc: &Image) -> Box<PatternDict> {
        // GRAYMAX is at most kJBig2MaxPatternIndex, which the caller checks,
        // so neither the count nor the multiplication can overflow.
        let hdpats = (0..=self.graymax)
            .map(|gray| {
                bhdc.sub_image(
                    (u32::from(self.hdpw).wrapping_mul(gray)) as i32,
                    0,
                    i32::from(self.hdpw),
                    i32::from(self.hdph),
                )
            })
            .collect();
        Box::new(PatternDict::new(hdpats))
    }

    /// `CreateGRDProc`
    fn create_grd_proc(&self) -> Option<GrdProc<'static>> {
        let width = self
            .graymax
            .wrapping_add(1)
            .wrapping_mul(u32::from(self.hdpw));
        let height = u32::from(self.hdph);
        if width > JBIG2_MAX_IMAGE_SIZE as u32 || height > JBIG2_MAX_IMAGE_SIZE as u32 {
            return None;
        }

        let mut grd = GrdProc::new();
        grd.mmr = self.hdmmr;
        grd.gbw = width;
        grd.gbh = height;
        Some(grd)
    }
}
