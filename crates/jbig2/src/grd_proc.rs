// Copyright 2015 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_grd_proc.cpp, jbig2_grd_proc.h

use crate::arith_decoder::{ArithCtx, ArithDecoder};
use crate::bit_stream::BitStream;
use crate::deps::{FxCodecStatus, Rect, fax_g4_decode};
use crate::image::{Image, Line};

/// `TemplateTraits<kTemplate>`: the generic region templates (6.2.5.3), for
/// the optimized decoders that handle the nominal AT pixel positions.
trait TemplateTraits {
    /// The context in which SLTP is decoded (6.2.5.7).
    const TP_CONTEXT: u32;
    const CONTEXT_MASK: u32;
    const ROW1_SHIFT: u32;
    const ROW1_CONTEXT_MASK: u32;
    const ROW1_BIT_MASK: u32;
    const HAS_ROW2: bool;
    const ROW2_SHIFT: u32;
    const ROW2_CONTEXT_MASK: u32;
    const ROW2_BIT_MASK: u32;
    // TODO(crbug.com/567627774): Why is the height only trimmed for template 0?
    const TRIM_HEIGHT: bool;
    /// Whether the progressive decoder checks for a pause only every 50 rows.
    /// Nothing pauses in this port; kept for the record.
    #[allow(dead_code)]
    const PAUSE_EVERY_50_ROWS: bool;
    /// The number of context bits, which is how many contexts the decoder
    /// needs: 1 << CONTEXT_BITS.
    const CONTEXT_BITS: u32;
}

struct Template0;
struct Template1;
struct Template2;
struct Template3;

impl TemplateTraits for Template0 {
    const TP_CONTEXT: u32 = 0x9b25;
    const CONTEXT_MASK: u32 = 0x7bf7;
    const ROW1_SHIFT: u32 = 0;
    const ROW1_CONTEXT_MASK: u32 = 0x07f0;
    const ROW1_BIT_MASK: u32 = 0x0010;
    const HAS_ROW2: bool = true;
    const ROW2_SHIFT: u32 = 6;
    const ROW2_CONTEXT_MASK: u32 = 0xf800;
    const ROW2_BIT_MASK: u32 = 0x0800;
    const TRIM_HEIGHT: bool = true;
    const PAUSE_EVERY_50_ROWS: bool = false;
    const CONTEXT_BITS: u32 = 16;
}

impl TemplateTraits for Template1 {
    const TP_CONTEXT: u32 = 0x0795;
    const CONTEXT_MASK: u32 = 0x0efb;
    const ROW1_SHIFT: u32 = 1;
    const ROW1_CONTEXT_MASK: u32 = 0x01f8;
    const ROW1_BIT_MASK: u32 = 0x0008;
    const HAS_ROW2: bool = true;
    const ROW2_SHIFT: u32 = 4;
    const ROW2_CONTEXT_MASK: u32 = 0x1e00;
    const ROW2_BIT_MASK: u32 = 0x0200;
    const TRIM_HEIGHT: bool = false;
    const PAUSE_EVERY_50_ROWS: bool = false;
    const CONTEXT_BITS: u32 = 13;
}

impl TemplateTraits for Template2 {
    const TP_CONTEXT: u32 = 0x00e5;
    const CONTEXT_MASK: u32 = 0x01bd;
    const ROW1_SHIFT: u32 = 3;
    const ROW1_CONTEXT_MASK: u32 = 0x007c;
    const ROW1_BIT_MASK: u32 = 0x0004;
    const HAS_ROW2: bool = true;
    const ROW2_SHIFT: u32 = 1;
    const ROW2_CONTEXT_MASK: u32 = 0x0380;
    const ROW2_BIT_MASK: u32 = 0x0080;
    const TRIM_HEIGHT: bool = false;
    const PAUSE_EVERY_50_ROWS: bool = true;
    const CONTEXT_BITS: u32 = 10;
}

impl TemplateTraits for Template3 {
    const TP_CONTEXT: u32 = 0x0195;
    const CONTEXT_MASK: u32 = 0x01f7;
    const ROW1_SHIFT: u32 = 1;
    const ROW1_CONTEXT_MASK: u32 = 0x03f0;
    const ROW1_BIT_MASK: u32 = 0x0010;
    // Template 3 only looks one row up. ROW2_SHIFT and ROW2_CONTEXT_MASK are
    // only used under `if HAS_ROW2`.
    const HAS_ROW2: bool = false;
    const ROW2_SHIFT: u32 = 0;
    const ROW2_CONTEXT_MASK: u32 = 0;
    const ROW2_BIT_MASK: u32 = 0;
    const TRIM_HEIGHT: bool = false;
    const PAUSE_EVERY_50_ROWS: bool = false;
    const CONTEXT_BITS: u32 = 10;
}

/// `UnoptTemplateTraits<kTemplate>`: the generic region templates again, for
/// the unoptimized decoders that handle any AT pixel positions.
trait UnoptTemplateTraits {
    /// The traits of the optimized decoder of the same template.
    type Opt: TemplateTraits;
    const HAS_ROW2: bool;
    /// Template 0 has four AT pixels, the others one.
    const HAS_FOUR_AT_PIXELS: bool;
    // The number of context pixels in the current row and in the rows above,
    // and how many of a row above's are to the right of the current pixel.
    const CURRENT_ROW_PIXELS: u32;
    const ROW1_PIXELS: u32;
    const ROW1_PIXELS_AHEAD: u32;
    const ROW2_PIXELS: u32;
    const ROW2_PIXELS_AHEAD: u32;

    // The context is, from bit 0 up: the current row's pixels, AT pixel 1, row
    // 1's pixels, AT pixels 2 and 3 (template 0 only), row 2's pixels, AT pixel
    // 4 (template 0 only).
    const AT1_SHIFT: u32 = Self::CURRENT_ROW_PIXELS;
    const ROW1_SHIFT: u32 = Self::AT1_SHIFT + 1;
    const AT2_SHIFT: u32 = Self::ROW1_SHIFT + Self::ROW1_PIXELS;
    const ROW2_SHIFT: u32 = Self::AT2_SHIFT + if Self::HAS_FOUR_AT_PIXELS { 2 } else { 0 };
    const CURRENT_ROW_MASK: u32 = (1 << Self::CURRENT_ROW_PIXELS) - 1;
    const ROW1_MASK: u32 = (1 << Self::ROW1_PIXELS) - 1;
    const ROW2_MASK: u32 = (1 << Self::ROW2_PIXELS) - 1;
}

impl UnoptTemplateTraits for Template0 {
    type Opt = Template0;
    const HAS_ROW2: bool = true;
    const HAS_FOUR_AT_PIXELS: bool = true;
    const CURRENT_ROW_PIXELS: u32 = 4;
    const ROW1_PIXELS: u32 = 5;
    const ROW1_PIXELS_AHEAD: u32 = 2;
    const ROW2_PIXELS: u32 = 3;
    const ROW2_PIXELS_AHEAD: u32 = 1;
}

impl UnoptTemplateTraits for Template1 {
    type Opt = Template1;
    const HAS_ROW2: bool = true;
    const HAS_FOUR_AT_PIXELS: bool = false;
    const CURRENT_ROW_PIXELS: u32 = 3;
    const ROW1_PIXELS: u32 = 5;
    const ROW1_PIXELS_AHEAD: u32 = 2;
    const ROW2_PIXELS: u32 = 4;
    const ROW2_PIXELS_AHEAD: u32 = 2;
}

impl UnoptTemplateTraits for Template2 {
    type Opt = Template2;
    const HAS_ROW2: bool = true;
    const HAS_FOUR_AT_PIXELS: bool = false;
    const CURRENT_ROW_PIXELS: u32 = 2;
    const ROW1_PIXELS: u32 = 4;
    const ROW1_PIXELS_AHEAD: u32 = 1;
    const ROW2_PIXELS: u32 = 3;
    const ROW2_PIXELS_AHEAD: u32 = 1;
}

impl UnoptTemplateTraits for Template3 {
    type Opt = Template3;
    const HAS_ROW2: bool = false;
    const HAS_FOUR_AT_PIXELS: bool = false;
    const CURRENT_ROW_PIXELS: u32 = 4;
    const ROW1_PIXELS: u32 = 5;
    const ROW1_PIXELS_AHEAD: u32 = 1;
    // Template 3 only looks one row up.
    const ROW2_PIXELS: u32 = 0;
    const ROW2_PIXELS_AHEAD: u32 = 0;
}

/// `LineLayout`
#[derive(Clone, Copy)]
struct LineLayout {
    full_bytes: u32,
    /// Range of values is [1, 8].
    last_byte_bits: u32,
}

/// `DecodeUniformBytes`: tries to decode the output byte at `cc` in one
/// step. Where the current context is all white and the eight bits the rows
/// above bring into the context next are too, the context stays the same
/// for all eight pixels as long as they come out white. If white is that
/// context's more probable symbol and the decoder can tell that eight of
/// those decodes take its common path, all 8 pixels used the same context
/// and only its internal state needs updating. All black works the same way.
///
/// `val_prev2` and `val_prev1` are the caller's shift registers of the rows
/// above, already holding the byte after `cc`.
/// Returns the number of bytes written to `out`, 0 if none.
fn decode_uniform_bytes<T: TemplateTraits>(
    decoder: &mut ArithDecoder,
    contexts: &[ArithCtx],
    context: u32,
    val_prev2: u32,
    val_prev1: u32,
    out: &mut [u8],
    cc: u32,
) -> u32 {
    // The bits the rows above load into the context over the next 8 pixels.
    let mask2: u32 = T::ROW2_BIT_MASK * 0xff;
    let mask1: u32 = (T::ROW1_BIT_MASK << T::ROW1_SHIFT) * 0xff;
    // The context of a pixel whose neighbors are all black.
    let all_black: u32 = (T::CONTEXT_MASK << 1) | 1 | T::ROW2_BIT_MASK | T::ROW1_BIT_MASK;

    if decoder.is_complete() {
        return 0;
    }
    let value: u8 = if context == 0 {
        0
    } else if context == all_black {
        0xff
    } else {
        return 0;
    };
    let expect2 = if value != 0 { mask2 } else { 0 };
    let expect1 = if value != 0 { mask1 } else { 0 };
    let cx = &contexts[context as usize];
    if (val_prev2 & mask2) != expect2
        || (val_prev1 & mask1) != expect1
        || cx.mps() != u32::from(value & 1)
        || !decoder.decode_mps_run(cx, 8)
    {
        return 0;
    }
    out[cc as usize] = value;
    1
}

/// `DecodeOpt3Row`: decodes row `row` into `line`. `prev1` and `prev2` are
/// the two rows above it, as far as they exist. Returns false if data runs
/// out.
fn decode_opt3_row<T: TemplateTraits>(
    decoder: &mut ArithDecoder,
    contexts: &mut [ArithCtx],
    row: u32,
    prev2: &[u8],
    prev1: &[u8],
    line: &mut [u8],
    layout: LineLayout,
) -> bool {
    let full_bytes = layout.full_bytes as usize;
    if row < (if T::HAS_ROW2 { 2 } else { 1 }) {
        let has_prev1 = row > 0;
        let mut val_prev: u32 = if has_prev1 { u32::from(prev1[0]) } else { 0 };
        let mut context = (val_prev >> T::ROW1_SHIFT) & T::ROW1_CONTEXT_MASK;
        for cc in 0..full_bytes {
            if has_prev1 {
                val_prev = (val_prev << 8) | u32::from(prev1[cc + 1]);
            }
            let mut byte: u8 = 0;
            for k in (0..8u32).rev() {
                if decoder.is_complete() {
                    return false;
                }
                let bit = decoder.decode(&mut contexts[context as usize]) as u32;
                byte |= (bit as u8) << k;
                context = ((context & T::CONTEXT_MASK) << 1)
                    | bit
                    | ((val_prev >> (k + T::ROW1_SHIFT)) & T::ROW1_BIT_MASK);
            }
            line[cc] = byte;
        }
        val_prev <<= 8;
        let mut byte: u8 = 0;
        for k in 0..layout.last_byte_bits {
            if decoder.is_complete() {
                return false;
            }
            let bit = decoder.decode(&mut contexts[context as usize]) as u32;
            byte |= (bit as u8) << (7 - k);
            context = ((context & T::CONTEXT_MASK) << 1)
                | bit
                | ((val_prev >> (7 - k + T::ROW1_SHIFT)) & T::ROW1_BIT_MASK);
        }
        line[full_bytes] = byte;
        return true;
    }

    let mut val_prev2: u32 = 0;
    let mut context: u32 = 0;
    if T::HAS_ROW2 {
        val_prev2 = u32::from(prev2[0]) << T::ROW2_SHIFT;
        context = val_prev2 & T::ROW2_CONTEXT_MASK;
    }
    let mut val_prev1: u32 = u32::from(prev1[0]);
    context |= (val_prev1 >> T::ROW1_SHIFT) & T::ROW1_CONTEXT_MASK;
    let mut cc: u32 = 0;
    while cc < layout.full_bytes {
        if T::HAS_ROW2 {
            val_prev2 = (val_prev2 << 8) | (u32::from(prev2[cc as usize + 1]) << T::ROW2_SHIFT);
        }
        val_prev1 = (val_prev1 << 8) | u32::from(prev1[cc as usize + 1]);
        let uniform =
            decode_uniform_bytes::<T>(decoder, contexts, context, val_prev2, val_prev1, line, cc);
        if uniform != 0 {
            cc += uniform;
            continue;
        }
        let mut byte: u8 = 0;
        for k in (0..8u32).rev() {
            if decoder.is_complete() {
                return false;
            }
            let bit = decoder.decode(&mut contexts[context as usize]) as u32;
            byte |= (bit as u8) << k;
            context = ((context & T::CONTEXT_MASK) << 1)
                | bit
                | ((val_prev2 >> k) & T::ROW2_BIT_MASK)
                | ((val_prev1 >> (k + T::ROW1_SHIFT)) & T::ROW1_BIT_MASK);
        }
        line[cc as usize] = byte;
        cc += 1;
    }
    val_prev2 <<= 8;
    val_prev1 <<= 8;
    let mut byte: u8 = 0;
    for k in 0..layout.last_byte_bits {
        if decoder.is_complete() {
            return false;
        }
        let bit = decoder.decode(&mut contexts[context as usize]) as u32;
        byte |= (bit as u8) << (7 - k);
        context = ((context & T::CONTEXT_MASK) << 1)
            | bit
            | ((val_prev2 >> (7 - k)) & T::ROW2_BIT_MASK)
            | ((val_prev1 >> (7 - k + T::ROW1_SHIFT)) & T::ROW1_BIT_MASK);
    }
    line[full_bytes] = byte;
    true
}

/// `GetLineLayout`. `width` is above 0.
fn get_line_layout(width: u32) -> LineLayout {
    // Note that this deliberately represents 8 bits as:
    // full_bytes = 0 and last_byte_bits = 8.
    LineLayout {
        full_bytes: (width - 1) / 8,
        last_byte_bits: ((width - 1) & 7) + 1,
    }
}

/// `CJBig2_GRDProc::ProgressiveArithDecodeState`. There is no pause
/// indicator in it: this port decodes to the end.
pub struct ProgressiveArithDecodeState<'p, 's, 'a> {
    pub image: &'p mut Option<Image>,
    pub arith_decoder: &'p mut ArithDecoder<'s, 'a>,
    pub gb_contexts: &'p mut [ArithCtx],
}

/// `CJBig2_GRDProc`: the generic region decoding procedure (6.2).
pub struct GrdProc<'k> {
    pub mmr: bool,
    pub tpgdon: bool,
    pub useskip: bool,
    pub gbtemplate: u8,
    pub gbw: u32,
    pub gbh: u32,
    pub skip: Option<&'k Image>,
    pub gbat: [i8; 8],

    loop_index: u32,
    // The rows the optimized decoders are at: where C++ keeps spans that
    // start at a row and run to the end of the image, these are the offsets
    // of the rows in the image's data.
    line_prev2: Option<usize>,
    line_prev1: Option<usize>,
    line: Option<usize>,
    progressive_status: FxCodecStatus,
    decode_type: u16,
    ltp: i32,
    replace_rect: Rect,
}

impl Default for GrdProc<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'k> GrdProc<'k> {
    pub fn new() -> Self {
        Self {
            mmr: false,
            tpgdon: false,
            useskip: false,
            gbtemplate: 0,
            gbw: 0,
            gbh: 0,
            skip: None,
            gbat: [0; 8],
            loop_index: 0,
            line_prev2: None,
            line_prev1: None,
            line: None,
            progressive_status: FxCodecStatus::DecodeReady,
            decode_type: 0,
            ltp: 0,
            replace_rect: Rect::default(),
        }
    }

    /// `GetReplaceRect`
    pub fn get_replace_rect(&self) -> &Rect {
        &self.replace_rect
    }

    /// `UseTemplate0Opt3`
    fn use_template0_opt3(&self) -> bool {
        self.gbat == [3, -1, -3, -1, 2, -2, -2, -2] && !self.useskip
    }

    /// `UseTemplate1Opt3`
    fn use_template1_opt3(&self) -> bool {
        self.gbat[0] == 3 && self.gbat[1] == -1 && !self.useskip
    }

    /// `UseTemplate23Opt3`
    fn use_template23_opt3(&self) -> bool {
        self.gbat[0] == 2 && self.gbat[1] == -1 && !self.useskip
    }

    /// `DecodeArith`: decodes a whole region. `None` on failure; for a size
    /// that is not valid, an image without data.
    pub fn decode_arith(
        &mut self,
        arith_decoder: &mut ArithDecoder,
        gb_contexts: &mut [ArithCtx],
    ) -> Option<Image> {
        if !Image::is_valid_image_size(self.gbw as i32, self.gbh as i32) {
            return Some(Image::new(self.gbw as i32, self.gbh as i32));
        }

        let mut image: Option<Image> = None;
        let status = {
            let mut state = ProgressiveArithDecodeState {
                image: &mut image,
                arith_decoder,
                gb_contexts,
            };
            self.start_decode_arith(&mut state)
        };
        self.finish_decode();
        if status != FxCodecStatus::DecodeFinished {
            return None;
        }
        image
    }

    /// `StartDecodeArith`
    pub fn start_decode_arith(&mut self, state: &mut ProgressiveArithDecodeState) -> FxCodecStatus {
        if !Image::is_valid_image_size(self.gbw as i32, self.gbh as i32) {
            self.progressive_status = FxCodecStatus::DecodeFinished;
            return FxCodecStatus::DecodeFinished;
        }
        self.progressive_status = FxCodecStatus::DecodeReady;
        let image = state
            .image
            .get_or_insert_with(|| Image::new(self.gbw as i32, self.gbh as i32));
        // The decoders below take the image to be GBW by GBH. An image the
        // caller made in another size is as unusable as one without data.
        if !image.has_data()
            || image.width() != self.gbw as i32
            || image.height() != self.gbh as i32
        {
            *state.image = None;
            self.progressive_status = FxCodecStatus::Error;
            return FxCodecStatus::Error;
        }
        image.fill(false);
        self.decode_type = 1;
        self.ltp = 0;
        self.line_prev2 = None;
        self.line_prev1 = None;
        self.line = None;
        self.loop_index = 0;
        self.progressive_decode_arith(state)
    }

    /// `ProgressiveDecodeArith`
    fn progressive_decode_arith(
        &mut self,
        state: &mut ProgressiveArithDecodeState,
    ) -> FxCodecStatus {
        let iline = self.loop_index as i32;

        self.progressive_status = match self.gbtemplate {
            0 => {
                if self.use_template0_opt3() {
                    self.progressive_decode_arith_opt3::<Template0>(state)
                } else {
                    self.progressive_decode_arith_unopt::<Template0>(state)
                }
            }
            1 => {
                if self.use_template1_opt3() {
                    self.progressive_decode_arith_opt3::<Template1>(state)
                } else {
                    self.progressive_decode_arith_unopt::<Template1>(state)
                }
            }
            2 => {
                if self.use_template23_opt3() {
                    self.progressive_decode_arith_opt3::<Template2>(state)
                } else {
                    self.progressive_decode_arith_unopt::<Template2>(state)
                }
            }
            _ => {
                if self.use_template23_opt3() {
                    self.progressive_decode_arith_opt3::<Template3>(state)
                } else {
                    self.progressive_decode_arith_unopt::<Template3>(state)
                }
            }
        };

        self.replace_rect.left = 0;
        self.replace_rect.right = state.image.as_ref().map_or(0, Image::width);
        self.replace_rect.top = iline;
        self.replace_rect.bottom = self.loop_index as i32;
        if self.progressive_status == FxCodecStatus::DecodeFinished {
            self.loop_index = 0;
        }

        self.progressive_status
    }

    /// `StartDecodeMMR`: decodes a region coded with MMR (6.2.6) from the
    /// stream's current position, and leaves the stream after it.
    pub fn start_decode_mmr(
        &mut self,
        image_out: &mut Option<Image>,
        stream: &mut BitStream,
    ) -> FxCodecStatus {
        let mut image = Image::new(self.gbw as i32, self.gbh as i32);
        if image.span().is_empty() {
            *image_out = None;
            self.progressive_status = FxCodecStatus::Error;
            return self.progressive_status;
        }
        let mut bitpos = stream.get_bit_pos();
        let stride = image.stride();
        bitpos = fax_g4_decode(
            stream.get_buf_span(),
            bitpos as i32,
            self.gbw as i32,
            self.gbh as i32,
            stride,
            image.span_mut(),
        ) as u32;
        stream.set_bit_pos(bitpos);
        for elem in image.span_mut() {
            *elem = !*elem;
        }
        self.progressive_status = FxCodecStatus::DecodeFinished;
        self.replace_rect.left = 0;
        self.replace_rect.right = image.width();
        self.replace_rect.top = 0;
        self.replace_rect.bottom = image.height();
        *image_out = Some(image);
        self.progressive_status
    }

    /// `ContinueDecode`. Nothing pauses in this port, so there is never
    /// anything to continue; kept as the counterpart of the C++ method.
    pub fn continue_decode(&mut self, state: &mut ProgressiveArithDecodeState) -> FxCodecStatus {
        if self.progressive_status != FxCodecStatus::DecodeToBeContinued {
            return self.progressive_status;
        }

        if self.decode_type != 1 {
            self.progressive_status = FxCodecStatus::Error;
            return self.progressive_status;
        }
        self.progressive_decode_arith(state)
    }

    /// `FinishDecode`
    pub fn finish_decode(&mut self) {
        self.line_prev2 = None;
        self.line_prev1 = None;
        self.line = None;
    }

    /// `ProgressiveDecodeArithOpt3<kTemplate>`: the decoders for the nominal
    /// AT pixel positions of each template.
    fn progressive_decode_arith_opt3<T: TemplateTraits>(
        &mut self,
        state: &mut ProgressiveArithDecodeState,
    ) -> FxCodecStatus {
        let Some(image) = state.image.as_mut() else {
            return FxCodecStatus::Error;
        };
        let contexts = &mut *state.gb_contexts;
        if contexts.len() < (1usize << T::CONTEXT_BITS) || self.gbw == 0 {
            return FxCodecStatus::Error;
        }
        if self.line.is_none() {
            self.line = Some(0);
        }
        let layout = get_line_layout(self.gbw);
        let stride = image.stride() as usize;
        let height = if T::TRIM_HEIGHT {
            self.gbh & 0x7fff_ffff
        } else {
            self.gbh
        };
        while self.loop_index < height {
            if self.tpgdon {
                if state.arith_decoder.is_complete() {
                    return FxCodecStatus::Error;
                }
                self.ltp ^= state
                    .arith_decoder
                    .decode(&mut contexts[T::TP_CONTEXT as usize]);
            }
            let Some(line_offset) = self.line else {
                return FxCodecStatus::Error;
            };
            // Cannot happen with an image of GBW by GBH, which
            // `start_decode_arith()` has made sure of.
            if line_offset + stride > image.span().len() {
                return FxCodecStatus::Error;
            }
            if self.ltp != 0 {
                self.copy_prev_line(image);
            } else {
                // The rows above end where this one starts.
                let (above, current) = image.span_mut().split_at_mut(line_offset);
                let prev1 = self.line_prev1.map_or(&[][..], |offset| &above[offset..]);
                let prev2 = self.line_prev2.map_or(&[][..], |offset| &above[offset..]);
                if !decode_opt3_row::<T>(
                    state.arith_decoder,
                    contexts,
                    self.loop_index,
                    prev2,
                    prev1,
                    current,
                    layout,
                ) {
                    return FxCodecStatus::Error;
                }
            }
            self.advance_line(image);
            self.loop_index += 1;
        }
        self.progressive_status = FxCodecStatus::DecodeFinished;
        FxCodecStatus::DecodeFinished
    }

    /// `ProgressiveDecodeArithUnopt<kTemplate>`: the decoders for any AT
    /// pixel positions, and for USESKIP.
    fn progressive_decode_arith_unopt<T: UnoptTemplateTraits>(
        &mut self,
        state: &mut ProgressiveArithDecodeState,
    ) -> FxCodecStatus {
        let Some(image) = state.image.as_mut() else {
            return FxCodecStatus::Error;
        };
        let gb_contexts = &mut *state.gb_contexts;
        if gb_contexts.len() < (1usize << <T::Opt as TemplateTraits>::CONTEXT_BITS) {
            return FxCodecStatus::Error;
        }
        let arith_decoder = &mut *state.arith_decoder;
        let gbat = self.gbat;
        // `loop_index_ + GBAT[n]` and `w + GBAT[n]` are `uint32_t` sums in
        // C++ that wrap around and then become an `int32_t`.
        let at = |base: u32, offset: i8| base.wrapping_add(offset as u32) as i32;

        let mut row_write: Line = image.get_line(self.loop_index.wrapping_sub(1) as i32);
        let mut row_prev1: Line = image.get_line(self.loop_index.wrapping_sub(2) as i32);
        let mut row_prev2: Line;
        while self.loop_index < self.gbh {
            row_prev2 = row_prev1;
            row_prev1 = row_write;
            row_write = image.get_line(self.loop_index as i32);
            if self.tpgdon {
                if arith_decoder.is_complete() {
                    return FxCodecStatus::Error;
                }
                self.ltp ^= arith_decoder
                    .decode(&mut gb_contexts[<T::Opt as TemplateTraits>::TP_CONTEXT as usize]);
            }
            if self.ltp != 0 {
                image.copy_line(row_write, row_prev1);
            } else {
                // USESKIP without a SKIP bitmap skips nothing; C++ would
                // dereference a null pointer.
                let skip = if self.useskip { self.skip } else { None };
                let row_skip =
                    skip.map_or(Line::EMPTY, |skip| skip.get_line(self.loop_index as i32));
                let row_gbat0 = image.get_line(at(self.loop_index, gbat[1]));
                let mut row_gbat1 = Line::EMPTY;
                let mut row_gbat2 = Line::EMPTY;
                let mut row_gbat3 = Line::EMPTY;
                if T::HAS_FOUR_AT_PIXELS {
                    row_gbat1 = image.get_line(at(self.loop_index, gbat[3]));
                    row_gbat2 = image.get_line(at(self.loop_index, gbat[5]));
                    row_gbat3 = image.get_line(at(self.loop_index, gbat[7]));
                }
                let mut val_prev2: u32 = 0;
                if T::HAS_ROW2 {
                    for i in 0..=T::ROW2_PIXELS_AHEAD {
                        val_prev2 = (val_prev2 << 1) | image.get_pixel(i as i32, row_prev2) as u32;
                    }
                }
                let mut val_prev1: u32 = 0;
                for i in 0..=T::ROW1_PIXELS_AHEAD {
                    val_prev1 = (val_prev1 << 1) | image.get_pixel(i as i32, row_prev1) as u32;
                }
                let mut val_current: u32 = 0;
                for w in 0..self.gbw {
                    let mut b_val: i32 = 0;
                    if skip.is_none_or(|skip| skip.get_pixel(w as i32, row_skip) == 0) {
                        let mut context = val_current;
                        context |=
                            (image.get_pixel(at(w, gbat[0]), row_gbat0) as u32) << T::AT1_SHIFT;
                        context |= val_prev1 << T::ROW1_SHIFT;
                        if T::HAS_FOUR_AT_PIXELS {
                            context |=
                                (image.get_pixel(at(w, gbat[2]), row_gbat1) as u32) << T::AT2_SHIFT;
                            context |= (image.get_pixel(at(w, gbat[4]), row_gbat2) as u32)
                                << (T::AT2_SHIFT + 1);
                            context |= (image.get_pixel(at(w, gbat[6]), row_gbat3) as u32)
                                << (T::ROW2_SHIFT + T::ROW2_PIXELS);
                        }
                        if T::HAS_ROW2 {
                            context |= val_prev2 << T::ROW2_SHIFT;
                        }
                        if arith_decoder.is_complete() {
                            return FxCodecStatus::Error;
                        }
                        b_val = arith_decoder.decode(&mut gb_contexts[context as usize]);
                    }
                    if b_val != 0 {
                        image.set_pixel(w as i32, row_write, b_val);
                    }
                    if T::HAS_ROW2 {
                        val_prev2 = ((val_prev2 << 1)
                            | image.get_pixel((w + T::ROW2_PIXELS_AHEAD + 1) as i32, row_prev2)
                                as u32)
                            & T::ROW2_MASK;
                    }
                    val_prev1 = ((val_prev1 << 1)
                        | image.get_pixel((w + T::ROW1_PIXELS_AHEAD + 1) as i32, row_prev1) as u32)
                        & T::ROW1_MASK;
                    val_current = ((val_current << 1) | b_val as u32) & T::CURRENT_ROW_MASK;
                }
            }
            self.loop_index += 1;
        }
        self.progressive_status = FxCodecStatus::DecodeFinished;
        FxCodecStatus::DecodeFinished
    }

    /// `AdvanceLine`
    fn advance_line(&mut self, image: &Image) {
        self.line_prev2 = self.line_prev1.take();
        let next_line = self.line.map(|offset| offset + image.stride() as usize);
        self.line_prev1 = self.line.take();
        self.line = next_line;
    }

    /// `CopyPrevLine`
    fn copy_prev_line(&mut self, image: &mut Image) {
        let (Some(prev1), Some(line)) = (self.line_prev1, self.line) else {
            return;
        };
        let stride = image.stride() as usize;
        let data = image.span_mut();
        if line + stride <= data.len() {
            data.copy_within(prev1..prev1 + stride, line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `static_assert`s of `ProgressiveDecodeArithUnopt`: at their
    /// nominal positions, the AT pixels extend the rows' runs of context
    /// bits. That is the layout the optimized decoders' masks describe.
    fn check_layout<T: UnoptTemplateTraits>() {
        let extra_at_pixels: u32 = if T::HAS_FOUR_AT_PIXELS { 1 } else { 0 };
        assert_eq!(<T::Opt as TemplateTraits>::ROW1_BIT_MASK, 1 << T::AT1_SHIFT);
        assert_eq!(
            <T::Opt as TemplateTraits>::ROW1_CONTEXT_MASK,
            (1 << (T::AT2_SHIFT + extra_at_pixels)) - (1 << T::AT1_SHIFT)
        );
        if T::HAS_ROW2 {
            assert_eq!(
                <T::Opt as TemplateTraits>::ROW2_BIT_MASK,
                1 << (T::ROW2_SHIFT - extra_at_pixels)
            );
            assert_eq!(
                <T::Opt as TemplateTraits>::ROW2_CONTEXT_MASK,
                (1 << (T::ROW2_SHIFT + T::ROW2_PIXELS + extra_at_pixels))
                    - (1 << (T::ROW2_SHIFT - extra_at_pixels))
            );
        }
        // The number of contexts covers every bit of the template.
        let top = if T::HAS_FOUR_AT_PIXELS {
            T::ROW2_SHIFT + T::ROW2_PIXELS + 1
        } else if T::HAS_ROW2 {
            T::ROW2_SHIFT + T::ROW2_PIXELS
        } else {
            T::AT2_SHIFT
        };
        assert_eq!(<T::Opt as TemplateTraits>::CONTEXT_BITS, top);
        assert!(<T::Opt as TemplateTraits>::TP_CONTEXT < (1 << top));
    }

    #[test]
    fn template_layouts() {
        check_layout::<Template0>();
        check_layout::<Template1>();
        check_layout::<Template2>();
        check_layout::<Template3>();
    }

    #[test]
    fn line_layout() {
        let layout = get_line_layout(1);
        assert_eq!((layout.full_bytes, layout.last_byte_bits), (0, 1));
        let layout = get_line_layout(8);
        assert_eq!((layout.full_bytes, layout.last_byte_bits), (0, 8));
        let layout = get_line_layout(9);
        assert_eq!((layout.full_bytes, layout.last_byte_bits), (1, 1));
        let layout = get_line_layout(65535);
        assert_eq!((layout.full_bytes, layout.last_byte_bits), (8191, 7));
    }
}

#[cfg(test)]
mod decode_tests {
    // PDFium has no unit test for this file. These decode what the encoder
    // of the test support makes, which follows T.88.
    use super::*;
    use crate::test_support::{
        GenericRegionEncoder, Rng, encode_generic_region, nominal_at, pixel, test_image,
    };

    const SIZES: [(i32, i32); 10] = [
        (1, 1),
        (3, 7),
        (8, 5),
        (9, 4),
        (16, 3),
        (31, 9),
        (32, 8),
        (33, 17),
        (100, 40),
        (257, 13),
    ];

    fn decode(
        data: &[u8],
        (w, h): (i32, i32),
        template: u8,
        at: &[i8; 8],
        tpgdon: bool,
        skip: Option<&Image>,
    ) -> (Option<Image>, FxCodecStatus) {
        let mut stream = BitStream::new(data, 0);
        let mut arith_decoder = ArithDecoder::new(&mut stream);
        let mut gb_contexts = vec![ArithCtx::new(); 1 << 16];
        let mut grd = GrdProc::new();
        grd.gbw = w as u32;
        grd.gbh = h as u32;
        grd.gbtemplate = template;
        grd.tpgdon = tpgdon;
        grd.gbat = *at;
        grd.useskip = skip.is_some();
        grd.skip = skip;
        let mut image = None;
        let mut state = ProgressiveArithDecodeState {
            image: &mut image,
            arith_decoder: &mut arith_decoder,
            gb_contexts: &mut gb_contexts,
        };
        let status = grd.start_decode_arith(&mut state);
        assert_eq!(grd.continue_decode(&mut state), status);
        (image, status)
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

    #[test]
    fn round_trip_every_template() {
        // Nominal AT pixels take the optimized decoders, any others the
        // unoptimized ones; with and without typical prediction.
        let custom_at: [i8; 8] = [-5, 0, 4, -1, -7, -3, 6, -2];
        let mut count = 0;
        for template in 0..4u8 {
            for at in [nominal_at(template), custom_at] {
                for tpgdon in [false, true] {
                    for (n, &(w, h)) in SIZES.iter().enumerate() {
                        let mut image = test_image(w, h, n as u64);
                        if tpgdon && h > 6 {
                            // Some rows that repeat the one above.
                            image.copy_line(image.get_line(3), image.get_line(2));
                            image.copy_line(image.get_line(4), image.get_line(2));
                            image.copy_line(image.get_line(h - 1), image.get_line(h - 2));
                        }
                        let data = encode_generic_region(&image, template, &at, tpgdon);
                        let (decoded, status) = decode(&data, (w, h), template, &at, tpgdon, None);
                        assert_eq!(status, FxCodecStatus::DecodeFinished);
                        assert_same(&image, &decoded.expect("an image"));
                        count += 1;
                    }
                }
            }
        }
        assert_eq!(count, 4 * 2 * 2 * 10);
    }

    #[test]
    fn round_trip_with_skip() {
        for template in 0..4u8 {
            let (w, h) = (70, 30);
            let mut image = test_image(w, h, 5);
            let mut skip = Image::new(w, h);
            for y in 0..h {
                for x in 0..w {
                    if (x + 2 * y) % 9 < 3 {
                        let line = skip.get_line(y);
                        skip.set_pixel(x, line, 1);
                        let line = image.get_line(y);
                        image.set_pixel(x, line, 0);
                    }
                }
            }
            let at = nominal_at(template);
            let mut encoder = GenericRegionEncoder::new();
            encoder.encode(&image, template, &at, false, Some(&skip));
            let data = encoder.finish();
            let (decoded, status) = decode(&data, (w, h), template, &at, false, Some(&skip));
            assert_eq!(status, FxCodecStatus::DecodeFinished);
            assert_same(&image, &decoded.expect("an image"));
        }
    }

    #[test]
    fn optimized_and_unoptimized_agree() {
        // Any data decodes to something. With the nominal AT pixels the
        // optimized decoder runs; a skip bitmap that skips nothing forces
        // the other one, which must see the same pixels in the same data.
        let mut rng = Rng::new(21);
        let mut count = 0;
        for template in 0..4u8 {
            for tpgdon in [false, true] {
                for &(w, h) in &SIZES {
                    for _ in 0..4 {
                        let mut data = rng.bytes((w * h) as usize / 4 + 64);
                        // No markers, so that the data does not end early.
                        for byte in &mut data {
                            if *byte == 0xff {
                                *byte = 0x7f;
                            }
                        }
                        let at = nominal_at(template);
                        let (optimized, status1) =
                            decode(&data, (w, h), template, &at, tpgdon, None);
                        let nothing_skipped = Image::new(w, h);
                        let (unoptimized, status2) =
                            decode(&data, (w, h), template, &at, tpgdon, Some(&nothing_skipped));
                        assert_eq!(status1, FxCodecStatus::DecodeFinished);
                        assert_eq!(status2, FxCodecStatus::DecodeFinished);
                        assert_same(
                            &optimized.expect("an image"),
                            &unoptimized.expect("an image"),
                        );
                        count += 1;
                    }
                }
            }
        }
        assert_eq!(count, 4 * 2 * 10 * 4);
    }

    #[test]
    fn data_that_ends_early() {
        // A region whose data runs out is an error, and leaves the rows
        // decoded so far.
        let image = test_image(64, 64, 9);
        for template in 0..4u8 {
            for at in [nominal_at(template), [-5, 0, 4, -1, -7, -3, 6, -2]] {
                let data = encode_generic_region(&image, template, &at, false);
                for len in [0, data.len() / 3, data.len() / 2] {
                    let (decoded, status) =
                        decode(&data[..len], (64, 64), template, &at, false, None);
                    assert_eq!(
                        status,
                        FxCodecStatus::Error,
                        "template {template} length {len}"
                    );
                    let decoded = decoded.expect("an image");
                    assert_eq!((decoded.width(), decoded.height()), (64, 64));
                }
            }
        }
    }

    #[test]
    fn sizes_that_are_not_valid() {
        for (w, h) in [(0, 0), (0, 5), (5, 0), (65536, 1), (1, 65536), (-1, 5)] {
            let (decoded, status) = decode(&[0x12, 0x34], (w, h), 0, &nominal_at(0), false, None);
            assert_eq!(status, FxCodecStatus::DecodeFinished);
            assert!(decoded.is_none());

            let mut stream = BitStream::new(&[0x12, 0x34], 0);
            let mut arith_decoder = ArithDecoder::new(&mut stream);
            let mut gb_contexts = vec![ArithCtx::new(); 1 << 16];
            let mut grd = GrdProc::new();
            grd.gbw = w as u32;
            grd.gbh = h as u32;
            // `DecodeArith` hands out an image of that size all the same,
            // which has no data unless the size is one an image can have.
            let image = grd.decode_arith(&mut arith_decoder, &mut gb_contexts);
            assert!(image.is_some_and(|image| image.has_data() == (w > 0 && h > 0)));
        }
    }
}
