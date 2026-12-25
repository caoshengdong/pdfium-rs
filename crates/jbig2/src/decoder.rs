// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_decoder.cpp, jbig2_decoder.h

use crate::context::Context;
use crate::deps::FxCodecStatus;
use crate::document_context::DocumentContext;

/// `fxcodec::Jbig2Context`: what a decode that was started keeps for
/// `Jbig2Decoder::continue_decode`.
///
/// C++ keeps the spans and the `CJBig2_Context` in here so that a paused
/// decode can go on. Nothing pauses in this port: `start_decode` decodes to
/// the end, and what is left to keep is the outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Jbig2Context {
    pub width: u32,
    pub height: u32,
    pub global_key: u64,
    pub src_key: u64,
    pub dest_pitch: u32,
    /// What `start_decode` returned, and `continue_decode` returns again.
    status: FxCodecStatus,
}

impl Default for Jbig2Context {
    fn default() -> Self {
        Self::new()
    }
}

impl Jbig2Context {
    pub fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            global_key: 0,
            src_key: 0,
            dest_pitch: 0,
            status: FxCodecStatus::Error,
        }
    }
}

/// The `Decode` helper of jbig2_decoder.cpp: once the page is decoded,
/// inverts it, since JBIG2 has 1 for black and the bitmap 0.
fn decode(
    jbig2_context: &Jbig2Context,
    status: FxCodecStatus,
    decode_success: bool,
    dest_buf: &mut [u8],
) -> FxCodecStatus {
    if status != FxCodecStatus::DecodeFinished {
        return status;
    }
    if !decode_success {
        return FxCodecStatus::Error;
    }
    // `height_ * dest_pitch_` is a `uint32_t` product in C++, and a buffer
    // shorter than that stops the program; `start_decode` has checked both.
    let byte_size = jbig2_context.height as usize * jbig2_context.dest_pitch as usize;
    let Some(pixels) = dest_buf.get_mut(..byte_size) else {
        return FxCodecStatus::Error;
    };
    for pix in pixels {
        *pix = !*pix;
    }
    FxCodecStatus::DecodeFinished
}

/// `fxcodec::Jbig2Decoder`
pub struct Jbig2Decoder;

impl Jbig2Decoder {
    /// `StartDecode`: decodes the page of the embedded JBIG2 stream
    /// `src_span`, with the segments of the stream's `JBIG2Globals` in
    /// `global_span` (empty if there is none), into `dest_buf`: `height`
    /// rows of `dest_pitch` bytes, one bit per pixel, most significant bit
    /// first, 0 for black. `dest_pitch` must be a multiple of 4.
    ///
    /// The keys identify the streams within the document (`KeyForCache` of
    /// the stream; 0 for none): `document_context` keeps the symbol
    /// dictionaries of global streams under them.
    ///
    /// Returns `DecodeFinished` or `Error`. After an error `dest_buf` holds
    /// what was decoded until then, not inverted.
    #[allow(clippy::too_many_arguments)]
    pub fn start_decode(
        jbig2_context: &mut Jbig2Context,
        document_context: &mut DocumentContext,
        width: u32,
        height: u32,
        src_span: &[u8],
        src_key: u64,
        global_span: &[u8],
        global_key: u64,
        dest_buf: &mut [u8],
        dest_pitch: u32,
        reject_large_regions_when_fuzzing: bool,
    ) -> FxCodecStatus {
        jbig2_context.width = width;
        jbig2_context.height = height;
        jbig2_context.src_key = src_key;
        jbig2_context.global_key = global_key;
        jbig2_context.dest_pitch = dest_pitch;
        jbig2_context.status = FxCodecStatus::Error;
        // `Fx2DSizeOrDie(height, dest_pitch)`, and a `dest_buf` that is
        // shorter: C++ stops the program.
        let Some(page_bytes) = height
            .checked_mul(dest_pitch)
            .and_then(|size| dest_buf.get_mut(..size as usize))
        else {
            return FxCodecStatus::Error;
        };
        page_bytes.fill(0);

        let (status, succeeded) = {
            let mut context = Context::create(
                global_span,
                global_key,
                src_span,
                src_key,
                document_context.get_symbol_dict_cache(),
            );

            if reject_large_regions_when_fuzzing {
                context.reject_large_regions_when_fuzzing();
            }

            let succeeded =
                context.get_first_page(dest_buf, width as i32, height as i32, dest_pitch as i32);
            (context.get_processing_status(), succeeded)
        };
        jbig2_context.status = decode(jbig2_context, status, succeeded, dest_buf);
        jbig2_context.status
    }

    /// `ContinueDecode`. `start_decode` never returns
    /// `DecodeToBeContinued`, so there is nothing to continue: this returns
    /// the status that `start_decode` ended with.
    pub fn continue_decode(jbig2_context: &mut Jbig2Context) -> FxCodecStatus {
        jbig2_context.status
    }
}
