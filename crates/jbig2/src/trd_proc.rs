// Copyright 2015 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_trd_proc.cpp, jbig2_trd_proc.h

use std::rc::Rc;

use crate::arith_decoder::{ArithCtx, ArithDecoder};
use crate::arith_int_decoder::{ArithIaidDecoder, ArithIntDecoder};
use crate::bit_stream::BitStream;
use crate::deps::{SafeI32, ceil_log2};
use crate::grrd_proc::GrrdProc;
use crate::huffman_decoder::{HuffmanDecoder, HuffmanValue};
use crate::huffman_table::HuffmanTable;
use crate::image::{ComposeOp, Image};

/// `CheckTRDDimension`: the size of a refined symbol, `dimension + delta`
/// as a `uint32_t`.
fn check_trd_dimension(dimension: u32, delta: i32) -> Option<u32> {
    u32::try_from(i64::from(dimension) + i64::from(delta)).ok()
}

/// `CheckTRDReferenceDimension`: `offset + (dimension >> shift)` as an
/// `int32_t`.
fn check_trd_reference_dimension(dimension: i32, shift: u32, offset: i32) -> Option<i32> {
    offset.checked_add(dimension >> shift)
}

/// `JBig2IntDecoderState`: the integer decoders a text region is decoded
/// with, which a symbol dictionary keeps across the text regions of its
/// aggregate symbols.
pub struct IntDecoderState {
    pub iadt: ArithIntDecoder,
    pub iafs: ArithIntDecoder,
    pub iads: ArithIntDecoder,
    pub iait: ArithIntDecoder,
    pub iari: ArithIntDecoder,
    pub iardw: ArithIntDecoder,
    pub iardh: ArithIntDecoder,
    pub iardx: ArithIntDecoder,
    pub iardy: ArithIntDecoder,
    pub iaid: ArithIaidDecoder,
}

impl IntDecoderState {
    pub fn new(sbsymcodelen: u8) -> Self {
        Self {
            iadt: ArithIntDecoder::new(),
            iafs: ArithIntDecoder::new(),
            iads: ArithIntDecoder::new(),
            iait: ArithIntDecoder::new(),
            iari: ArithIntDecoder::new(),
            iardw: ArithIntDecoder::new(),
            iardh: ArithIntDecoder::new(),
            iardx: ArithIntDecoder::new(),
            iardy: ArithIntDecoder::new(),
            iaid: ArithIaidDecoder::new(sbsymcodelen),
        }
    }
}

/// `JBig2Corner`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    BottomLeft = 0,
    TopLeft = 1,
    BottomRight = 2,
    TopRight = 3,
}

impl Corner {
    /// The `(JBig2Corner)` cast of a two-bit field.
    pub fn from_bits(bits: u32) -> Corner {
        match bits & 0x03 {
            0 => Corner::BottomLeft,
            1 => Corner::TopLeft,
            2 => Corner::BottomRight,
            _ => Corner::TopRight,
        }
    }
}

/// `CJBig2_TRDProc::ComposeData`
struct ComposeData {
    x: i32,
    y: i32,
    increment: u32,
}

/// `CJBig2_TRDProc`: the text region decoding procedure (6.4).
///
/// The symbols and the Huffman tables are shared with whoever made them
/// (`Rc`) where C++ points at them.
pub struct TrdProc {
    pub sbhuff: bool,
    pub sbrefine: bool,
    pub sbrtemplate: bool,
    pub transposed: bool,
    pub sbdefpixel: bool,
    pub sbdsoffset: i8,
    pub sbw: u32,
    pub sbh: u32,
    pub sbnuminstances: u32,
    pub sbstrips: u32,
    pub sbnumsyms: u32,
    pub sbsymcodes: HuffmanTable,
    pub sbsyms: Vec<Option<Rc<Image>>>,
    pub sbcombop: ComposeOp,
    pub refcorner: Corner,
    pub sbhufffs: Option<Rc<HuffmanTable>>,
    pub sbhuffds: Option<Rc<HuffmanTable>>,
    pub sbhuffdt: Option<Rc<HuffmanTable>>,
    pub sbhuffrdw: Option<Rc<HuffmanTable>>,
    pub sbhuffrdh: Option<Rc<HuffmanTable>>,
    pub sbhuffrdx: Option<Rc<HuffmanTable>>,
    pub sbhuffrdy: Option<Rc<HuffmanTable>>,
    pub sbhuffrsize: Option<Rc<HuffmanTable>>,
    pub sbrat: [i8; 4],
}

impl Default for TrdProc {
    fn default() -> Self {
        Self::new()
    }
}

/// An instance's bitmap: a symbol as it is, or a refined one.
enum InstanceBitmap {
    Symbol(Rc<Image>),
    Refined(Image),
}

impl InstanceBitmap {
    fn get(&self) -> &Image {
        match self {
            InstanceBitmap::Symbol(image) => image,
            InstanceBitmap::Refined(image) => image,
        }
    }
}

impl TrdProc {
    pub fn new() -> Self {
        Self {
            sbhuff: false,
            sbrefine: false,
            sbrtemplate: false,
            transposed: false,
            sbdefpixel: false,
            sbdsoffset: 0,
            sbw: 0,
            sbh: 0,
            sbnuminstances: 0,
            sbstrips: 0,
            sbnumsyms: 0,
            sbsymcodes: HuffmanTable::default(),
            sbsyms: Vec::new(),
            sbcombop: ComposeOp::Or,
            refcorner: Corner::BottomLeft,
            sbhufffs: None,
            sbhuffds: None,
            sbhuffdt: None,
            sbhuffrdw: None,
            sbhuffrdh: None,
            sbhuffrdx: None,
            sbhuffrdy: None,
            sbhuffrsize: None,
            sbrat: [0; 4],
        }
    }

    /// `DecodeHuffman`
    pub fn decode_huffman(
        &mut self,
        stream: &mut BitStream,
        gr_contexts: &mut [ArithCtx],
    ) -> Option<Image> {
        let mut sbreg = Image::new(self.sbw as i32, self.sbh as i32);
        if !sbreg.has_data() {
            return None;
        }

        // The caller sets every table the flags ask for; C++ dereferences
        // them unchecked.
        let sbhuffdt = self.sbhuffdt.clone()?;
        let sbhufffs = self.sbhufffs.clone()?;
        let sbhuffds = self.sbhuffds.clone()?;

        sbreg.fill(self.sbdefpixel);
        let initial_stript = HuffmanDecoder::new(stream)
            .decode_a_value(&sbhuffdt)
            .value()?;

        let mut stript = SafeI32::new(initial_stript);
        stript = stript.mul(i64::from(self.sbstrips));
        stript = stript.neg();
        let mut firsts = SafeI32::new(0);
        let mut ninstances: u32 = 0;
        while ninstances < self.sbnuminstances {
            let initial_dt = HuffmanDecoder::new(stream)
                .decode_a_value(&sbhuffdt)
                .value()?;

            let dt = SafeI32::new(initial_dt).mul(i64::from(self.sbstrips));
            stript = stript.add_safe(dt);
            let mut first = true;
            let mut curs = SafeI32::new(0);
            loop {
                if first {
                    let dfs = HuffmanDecoder::new(stream)
                        .decode_a_value(&sbhufffs)
                        .value()?;

                    firsts = firsts.add(i64::from(dfs));
                    curs = firsts;
                    first = false;
                } else {
                    let ids = match HuffmanDecoder::new(stream).decode_a_value(&sbhuffds) {
                        HuffmanValue::Oob => break,
                        HuffmanValue::Error => return None,
                        HuffmanValue::Value(ids) => ids,
                    };

                    curs = curs.add(i64::from(ids));
                    curs = curs.add(i64::from(self.sbdsoffset));
                }
                let mut curt: u8 = 0;
                if self.sbstrips != 1 {
                    let num_bits = u32::from(ceil_log2(self.sbstrips).max(1));
                    let val = stream.read_n_bits(num_bits)?;
                    curt = val as u8;
                }
                let ti = stript.add(i64::from(curt)).value()?;
                let idi = HuffmanDecoder::new(stream)
                    .decode_a_value(&self.sbsymcodes)
                    .value()?;
                let mut ri = false;
                if self.sbrefine {
                    ri = stream.read_1_bit()? != 0;
                }

                // The symbol code table only has codes for the symbols there
                // are, so IDI is one of them; C++ does not check.
                let symbol = self.sbsyms.get(usize::try_from(idi).ok()?)?;
                let ibi = if !ri {
                    symbol.clone().map(InstanceBitmap::Symbol)
                } else {
                    let (sbhuffrdw, sbhuffrdh, sbhuffrdx, sbhuffrdy, sbhuffrsize) = (
                        self.sbhuffrdw.clone()?,
                        self.sbhuffrdh.clone()?,
                        self.sbhuffrdx.clone()?,
                        self.sbhuffrdy.clone()?,
                        self.sbhuffrsize.clone()?,
                    );
                    let rdwi = HuffmanDecoder::new(stream)
                        .decode_a_value(&sbhuffrdw)
                        .value()?;
                    let rdhi = HuffmanDecoder::new(stream)
                        .decode_a_value(&sbhuffrdh)
                        .value()?;
                    let rdxi = HuffmanDecoder::new(stream)
                        .decode_a_value(&sbhuffrdx)
                        .value()?;
                    let rdyi = HuffmanDecoder::new(stream)
                        .decode_a_value(&sbhuffrdy)
                        .value()?;
                    let huffrsize = HuffmanDecoder::new(stream)
                        .decode_a_value(&sbhuffrsize)
                        .value()?;
                    stream.align_byte();
                    let tmp = stream.get_offset();
                    let iboi = symbol.as_ref()?;

                    let woi = check_trd_dimension(iboi.width() as u32, rdwi)?;
                    let hoi = check_trd_dimension(iboi.height() as u32, rdhi)?;

                    let grreferencedx = check_trd_reference_dimension(rdwi, 2, rdxi)?;
                    let grreferencedy = check_trd_reference_dimension(rdhi, 2, rdyi)?;

                    let mut grrd = GrrdProc::new();
                    grrd.grw = woi;
                    grrd.grh = hoi;
                    grrd.grtemplate = self.sbrtemplate;
                    grrd.grreference = Some(iboi.as_ref());
                    grrd.grreferencedx = grreferencedx;
                    grrd.grreferencedy = grreferencedy;
                    grrd.tpgron = false;
                    grrd.grat = self.sbrat;

                    let refined = {
                        let mut arith_decoder = ArithDecoder::new(stream);
                        grrd.decode(&mut arith_decoder, gr_contexts)?
                    };

                    stream.align_byte();
                    stream.add_offset(2);
                    if huffrsize as u32 != stream.get_offset().wrapping_sub(tmp) {
                        return None;
                    }
                    Some(InstanceBitmap::Refined(refined))
                };
                let Some(ibi) = ibi else {
                    continue;
                };

                let wi = ibi.get().width() as u32;
                let hi = ibi.get().height() as u32;
                // `WI - 1` and `HI - 1` are `uint32_t`: of an image without
                // a size they are huge, and the sum is no longer valid.
                if !self.transposed
                    && (self.refcorner == Corner::TopRight || self.refcorner == Corner::BottomRight)
                {
                    curs = curs.add(i64::from(wi.wrapping_sub(1)));
                } else if self.transposed
                    && (self.refcorner == Corner::BottomLeft
                        || self.refcorner == Corner::BottomRight)
                {
                    curs = curs.add(i64::from(hi.wrapping_sub(1)));
                }
                let si = curs.value()?;

                let compose = self.get_compose_data(si, ti, wi, hi);
                ibi.get().compose_to(
                    &mut sbreg,
                    i64::from(compose.x),
                    i64::from(compose.y),
                    self.sbcombop,
                );
                if compose.increment != 0 {
                    curs = curs.add(i64::from(compose.increment));
                }
                ninstances += 1;
            }
        }
        Some(sbreg)
    }

    /// `DecodeArith`
    pub fn decode_arith(
        &mut self,
        arith_decoder: &mut ArithDecoder,
        gr_contexts: &mut [ArithCtx],
        state: &mut IntDecoderState,
    ) -> Option<Image> {
        let mut sbreg = Image::new(self.sbw as i32, self.sbh as i32);
        if !sbreg.has_data() {
            return None;
        }

        let initial_stript = state.iadt.decode(arith_decoder)?;

        sbreg.fill(self.sbdefpixel);

        let mut stript = SafeI32::new(initial_stript);
        stript = stript.mul(i64::from(self.sbstrips));
        stript = stript.neg();
        let mut firsts = SafeI32::new(0);
        let mut ninstances: u32 = 0;
        while ninstances < self.sbnuminstances {
            let mut curs = SafeI32::new(0);
            let initial_dt = state.iadt.decode(arith_decoder)?;

            let dt = SafeI32::new(initial_dt).mul(i64::from(self.sbstrips));
            stript = stript.add_safe(dt);
            let mut first = true;
            loop {
                if first {
                    let dfs = state.iafs.decode(arith_decoder).unwrap_or(0);
                    firsts = firsts.add(i64::from(dfs));
                    curs = firsts;
                    first = false;
                } else {
                    let Some(ids) = state.iads.decode(arith_decoder) else {
                        break;
                    };

                    curs = curs.add(i64::from(ids));
                    curs = curs.add(i64::from(self.sbdsoffset));
                }
                if ninstances >= self.sbnuminstances {
                    break;
                }

                let mut curt: i32 = 0;
                if self.sbstrips != 1 {
                    curt = state.iait.decode(arith_decoder).unwrap_or(0);
                }

                let ti = stript.add(i64::from(curt)).value()?;
                let idi = state.iaid.decode(arith_decoder);
                if idi >= self.sbnumsyms {
                    return None;
                }

                let ri = if !self.sbrefine {
                    0
                } else {
                    state.iari.decode(arith_decoder).unwrap_or(0)
                };

                // SBSYMS has SBNUMSYMS entries.
                let symbol = self.sbsyms.get(idi as usize)?;
                let ibi = if ri == 0 {
                    symbol.clone().map(InstanceBitmap::Symbol)
                } else {
                    let rdwi = state.iardw.decode(arith_decoder).unwrap_or(0);
                    let rdhi = state.iardh.decode(arith_decoder).unwrap_or(0);
                    let rdxi = state.iardx.decode(arith_decoder).unwrap_or(0);
                    let rdyi = state.iardy.decode(arith_decoder).unwrap_or(0);
                    let iboi = symbol.as_ref()?;

                    let woi = check_trd_dimension(iboi.width() as u32, rdwi)?;
                    let hoi = check_trd_dimension(iboi.height() as u32, rdhi)?;

                    let grreferencedx = check_trd_reference_dimension(rdwi, 1, rdxi)?;
                    let grreferencedy = check_trd_reference_dimension(rdhi, 1, rdyi)?;

                    let mut grrd = GrrdProc::new();
                    grrd.grw = woi;
                    grrd.grh = hoi;
                    grrd.grtemplate = self.sbrtemplate;
                    grrd.grreference = Some(iboi.as_ref());
                    grrd.grreferencedx = grreferencedx;
                    grrd.grreferencedy = grreferencedy;
                    grrd.tpgron = false;
                    grrd.grat = self.sbrat;
                    grrd.decode(arith_decoder, gr_contexts)
                        .map(InstanceBitmap::Refined)
                };
                let ibi = ibi?;

                let wi = ibi.get().width() as u32;
                let hi = ibi.get().height() as u32;
                if !self.transposed
                    && (self.refcorner == Corner::TopRight || self.refcorner == Corner::BottomRight)
                {
                    curs = curs.add(i64::from(wi.wrapping_sub(1)));
                } else if self.transposed
                    && (self.refcorner == Corner::BottomLeft
                        || self.refcorner == Corner::BottomRight)
                {
                    curs = curs.add(i64::from(hi.wrapping_sub(1)));
                }
                let si = curs.value()?;

                let compose = self.get_compose_data(si, ti, wi, hi);
                ibi.get().compose_to(
                    &mut sbreg,
                    i64::from(compose.x),
                    i64::from(compose.y),
                    self.sbcombop,
                );
                if compose.increment != 0 {
                    curs = curs.add(i64::from(compose.increment));
                }
                ninstances += 1;
            }
        }
        Some(sbreg)
    }

    /// `GetComposeData`: where an instance of `wi` by `hi` goes, given its
    /// position along (`si`) and across (`ti`) the strip, and how far the
    /// position along the strip moves on.
    fn get_compose_data(&self, si: i32, ti: i32, wi: u32, hi: u32) -> ComposeData {
        // `SI - WI + 1` and its like mix `int32_t` and `uint32_t`: computed
        // unsigned, wrapping, and then taken as an `int32_t`.
        let sub = |a: i32, b: u32| (a as u32).wrapping_sub(b).wrapping_add(1) as i32;
        let mut results = ComposeData {
            x: 0,
            y: 0,
            increment: 0,
        };
        if !self.transposed {
            match self.refcorner {
                Corner::TopLeft => {
                    results.x = si;
                    results.y = ti;
                    results.increment = wi.wrapping_sub(1);
                }
                Corner::TopRight => {
                    results.x = sub(si, wi);
                    results.y = ti;
                }
                Corner::BottomLeft => {
                    results.x = si;
                    results.y = sub(ti, hi);
                    results.increment = wi.wrapping_sub(1);
                }
                Corner::BottomRight => {
                    results.x = sub(si, wi);
                    results.y = sub(ti, hi);
                }
            }
        } else {
            match self.refcorner {
                Corner::TopLeft => {
                    results.x = ti;
                    results.y = si;
                    results.increment = hi.wrapping_sub(1);
                }
                Corner::TopRight => {
                    results.x = sub(ti, wi);
                    results.y = si;
                    results.increment = hi.wrapping_sub(1);
                }
                Corner::BottomLeft => {
                    results.x = ti;
                    results.y = sub(si, hi);
                }
                Corner::BottomRight => {
                    results.x = sub(ti, wi);
                    results.y = sub(si, hi);
                }
            }
        }
        results
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimension_checks() {
        assert_eq!(check_trd_dimension(10, 5), Some(15));
        assert_eq!(check_trd_dimension(10, -10), Some(0));
        assert_eq!(check_trd_dimension(10, -11), None);
        assert_eq!(check_trd_dimension(u32::MAX, 1), None);
        assert_eq!(check_trd_reference_dimension(9, 1, 3), Some(7));
        assert_eq!(check_trd_reference_dimension(-9, 2, 3), Some(0));
        assert_eq!(check_trd_reference_dimension(i32::MAX, 1, i32::MAX), None);
    }

    #[test]
    fn compose_data() {
        let mut trd = TrdProc::new();
        let check = |trd: &TrdProc, expected: (i32, i32, u32)| {
            let data = trd.get_compose_data(100, 50, 7, 9);
            assert_eq!((data.x, data.y, data.increment), expected);
        };
        trd.refcorner = Corner::TopLeft;
        check(&trd, (100, 50, 6));
        trd.refcorner = Corner::TopRight;
        check(&trd, (94, 50, 0));
        trd.refcorner = Corner::BottomLeft;
        check(&trd, (100, 42, 6));
        trd.refcorner = Corner::BottomRight;
        check(&trd, (94, 42, 0));
        trd.transposed = true;
        trd.refcorner = Corner::TopLeft;
        check(&trd, (50, 100, 8));
        trd.refcorner = Corner::TopRight;
        check(&trd, (44, 100, 8));
        trd.refcorner = Corner::BottomLeft;
        check(&trd, (50, 92, 0));
        trd.refcorner = Corner::BottomRight;
        check(&trd, (44, 92, 0));
    }
}
