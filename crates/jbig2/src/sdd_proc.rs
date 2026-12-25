// Copyright 2015 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_sdd_proc.cpp, jbig2_sdd_proc.h

use std::rc::Rc;

use crate::arith_decoder::{ArithCtx, ArithDecoder};
use crate::arith_int_decoder::ArithIntDecoder;
use crate::bit_stream::BitStream;
use crate::define::JBIG2_MAX_IMAGE_SIZE;
use crate::deps::{ceil_div_u32, ceil_log2};
use crate::grd_proc::GrdProc;
use crate::grrd_proc::GrrdProc;
use crate::huffman_decoder::{HuffmanDecoder, HuffmanValue};
use crate::huffman_table::HuffmanTable;
use crate::image::{ComposeOp, Image};
use crate::symbol_dict::SymbolDict;
use crate::trd_proc::{Corner, IntDecoderState, TrdProc};

/// How many height classes without a symbol, or export runs of no length,
/// the arithmetic decoder of a symbol dictionary may hand out in a row.
/// This is not in PDFium, whose loops have no end when a decoder that has
/// run out of data, and then reads ones for ever, keeps producing such
/// values. No dictionary that an encoder made is affected: a height class
/// without symbols or two runs of no length in a row carry no information.
const MAX_STALLED_ROUNDS: u32 = 1 << 16;

/// How many bytes the bitmaps of the new symbols of one dictionary may take
/// together: as much as the largest single image may (`kMaxImageBytes`).
/// This is not in PDFium either, where a few bytes of damaged data can ask
/// for a million symbols of 65535 pixels a side, which are then decoded
/// from nothing and kept. No dictionary of symbols that fit on a page comes
/// near it.
const MAX_NEW_SYMBOL_BYTES: usize = 1 << 28;

/// The new symbols of a dictionary as they are decoded: SDNEWSYMS.
struct NewSymbols {
    images: Vec<Option<Rc<Image>>>,
    bytes: usize,
}

impl NewSymbols {
    fn new(sdnumnewsyms: u32) -> Self {
        Self {
            images: vec![None; sdnumnewsyms as usize],
            bytes: 0,
        }
    }

    /// Puts the symbol `index` in its place. `None` when there is no such
    /// place, or when the symbols have become too large.
    fn set(&mut self, index: u32, image: Option<Image>) -> Option<()> {
        if let Some(image) = image.as_ref() {
            self.bytes = self.bytes.checked_add(image.span().len())?;
            if self.bytes > MAX_NEW_SYMBOL_BYTES {
                return None;
            }
        }
        *self.images.get_mut(index as usize)? = image.map(Rc::new);
        Some(())
    }
}

/// The Huffman tables that the text region of an aggregate symbol is
/// decoded with: the standard tables B.6, B.8, B.11, B.15 and B.1.
struct AggregateTables {
    sbhufffs: Rc<HuffmanTable>,
    sbhuffds: Rc<HuffmanTable>,
    sbhuffdt: Rc<HuffmanTable>,
    sbhuffrd: Rc<HuffmanTable>,
    sbhuffrsize: Rc<HuffmanTable>,
}

impl AggregateTables {
    fn new() -> Self {
        Self {
            sbhufffs: Rc::new(HuffmanTable::new_standard(6)),
            sbhuffds: Rc::new(HuffmanTable::new_standard(8)),
            sbhuffdt: Rc::new(HuffmanTable::new_standard(11)),
            sbhuffrd: Rc::new(HuffmanTable::new_standard(15)),
            sbhuffrsize: Rc::new(HuffmanTable::new_standard(1)),
        }
    }
}

/// `CJBig2_SDDProc`: the symbol dictionary decoding procedure (6.5).
///
/// The input symbols and the Huffman tables are shared with whoever made
/// them (`Rc`) where C++ points at them.
#[derive(Default)]
pub struct SddProc {
    pub sdhuff: bool,
    pub sdrefagg: bool,
    pub sdrtemplate: bool,
    pub sdtemplate: u8,
    pub sdnuminsyms: u32,
    pub sdnumnewsyms: u32,
    pub sdnumexsyms: u32,
    pub sdinsyms: Vec<Option<Rc<Image>>>,
    pub sdhuffdh: Option<Rc<HuffmanTable>>,
    pub sdhuffdw: Option<Rc<HuffmanTable>>,
    pub sdhuffbmsize: Option<Rc<HuffmanTable>>,
    pub sdhuffagginst: Option<Rc<HuffmanTable>>,
    pub sdat: [i8; 8],
    pub sdrat: [i8; 4],
}

impl SddProc {
    pub fn new() -> Self {
        Self::default()
    }

    /// The decoder of the text region that makes up an aggregate symbol
    /// (6.5.8.2), as both `DecodeArith` and `DecodeHuffman` set it up.
    fn aggregate_trd_proc(
        &self,
        tables: &AggregateTables,
        symwidth: u32,
        hcheight: u32,
        refaggninst: u32,
        nsymsdecoded: u32,
        sdnewsyms: &[Option<Rc<Image>>],
    ) -> Option<TrdProc> {
        let mut decoder = TrdProc::new();
        decoder.sbhuff = self.sdhuff;
        decoder.sbrefine = true;
        decoder.sbw = symwidth;
        decoder.sbh = hcheight;
        decoder.sbnuminstances = refaggninst;
        decoder.sbstrips = 1;
        decoder.sbnumsyms = self.sdnuminsyms.wrapping_add(nsymsdecoded);
        let mut sbsyms: Vec<Option<Rc<Image>>> = Vec::with_capacity(decoder.sbnumsyms as usize);
        sbsyms.extend_from_slice(self.sdinsyms.get(..self.sdnuminsyms as usize)?);
        sbsyms.extend_from_slice(sdnewsyms.get(..nsymsdecoded as usize)?);
        decoder.sbsyms = sbsyms;
        decoder.sbdefpixel = false;
        decoder.sbcombop = ComposeOp::Or;
        decoder.transposed = false;
        decoder.refcorner = Corner::TopLeft;
        decoder.sbdsoffset = 0;
        decoder.sbhufffs = Some(tables.sbhufffs.clone());
        decoder.sbhuffds = Some(tables.sbhuffds.clone());
        decoder.sbhuffdt = Some(tables.sbhuffdt.clone());
        decoder.sbhuffrdw = Some(tables.sbhuffrd.clone());
        decoder.sbhuffrdh = Some(tables.sbhuffrd.clone());
        decoder.sbhuffrdx = Some(tables.sbhuffrd.clone());
        decoder.sbhuffrdy = Some(tables.sbhuffrd.clone());
        decoder.sbhuffrsize = Some(tables.sbhuffrsize.clone());
        decoder.sbrtemplate = self.sdrtemplate;
        decoder.sbrat = self.sdrat;
        Some(decoder)
    }

    /// The end of both decoders, once the export flags are known: the
    /// dictionary of the symbols that are exported.
    fn export_symbols(
        &self,
        exflags: &[bool],
        mut sdnewsyms: Vec<Option<Rc<Image>>>,
    ) -> Box<SymbolDict> {
        let mut dict = Box::new(SymbolDict::new());
        let mut j: u32 = 0;
        for (i, &exflag) in exflags.iter().enumerate() {
            if !exflag || j >= self.sdnumexsyms {
                continue;
            }
            if i < self.sdnuminsyms as usize {
                dict.add_image(self.sdinsyms.get(i).cloned().flatten());
            } else {
                dict.add_image(
                    sdnewsyms
                        .get_mut(i - self.sdnuminsyms as usize)
                        .and_then(Option::take),
                );
            }
            j += 1;
        }
        dict
    }

    /// `DecodeArith`
    pub fn decode_arith(
        &mut self,
        arith_decoder: &mut ArithDecoder,
        gb_contexts: &mut [ArithCtx],
        gr_contexts: &mut [ArithCtx],
    ) -> Option<Box<SymbolDict>> {
        let mut iadh = ArithIntDecoder::new();
        let mut iadw = ArithIntDecoder::new();
        let mut iaai = ArithIntDecoder::new();
        let mut iaex = ArithIntDecoder::new();
        let num_syms = self.sdnuminsyms.wrapping_add(self.sdnumnewsyms);
        let sbsymcodelena = ceil_log2(num_syms);
        let mut ids = IntDecoderState::new(sbsymcodelena);
        let mut sdnewsyms = NewSymbols::new(self.sdnumnewsyms);
        // C++ makes these anew for every aggregate symbol.
        let mut tables: Option<AggregateTables> = None;
        let mut hcheight: u32 = 0;
        let mut nsymsdecoded: u32 = 0;
        let mut stalled_rounds: u32 = 0;
        while nsymsdecoded < self.sdnumnewsyms {
            let nsymsdecoded_before = nsymsdecoded;
            let hcdh = iadh.decode(arith_decoder).unwrap_or(0);
            hcheight = hcheight.wrapping_add(hcdh as u32);
            if (hcheight as i32) < 0 || (hcheight as i32) > JBIG2_MAX_IMAGE_SIZE {
                return None;
            }
            let mut symwidth: u32 = 0;
            while let Some(dw) = iadw.decode(arith_decoder) {
                if nsymsdecoded >= self.sdnumnewsyms {
                    return None;
                }

                symwidth = symwidth.wrapping_add(dw as u32);
                if (symwidth as i32) < 0 || (symwidth as i32) > JBIG2_MAX_IMAGE_SIZE {
                    return None;
                }

                if hcheight == 0 || symwidth == 0 {
                    nsymsdecoded += 1;
                    continue;
                }
                let mut bs: Option<Image> = None;
                if !self.sdrefagg {
                    let mut grd = GrdProc::new();
                    grd.mmr = false;
                    grd.gbw = symwidth;
                    grd.gbh = hcheight;
                    grd.gbtemplate = self.sdtemplate;
                    grd.tpgdon = false;
                    grd.useskip = false;
                    grd.gbat = self.sdat;
                    bs = Some(grd.decode_arith(arith_decoder, gb_contexts)?);
                } else {
                    let refaggninst = iaai.decode(arith_decoder).unwrap_or(0) as u32;
                    if refaggninst > 1 {
                        let tables = tables.get_or_insert_with(AggregateTables::new);
                        let mut decoder = self.aggregate_trd_proc(
                            tables,
                            symwidth,
                            hcheight,
                            refaggninst,
                            nsymsdecoded,
                            &sdnewsyms.images,
                        )?;
                        bs = Some(decoder.decode_arith(arith_decoder, gr_contexts, &mut ids)?);
                    } else if refaggninst == 1 {
                        let sbnumsyms = self.sdnuminsyms.wrapping_add(nsymsdecoded);
                        let idi = ids.iaid.decode(arith_decoder);
                        if idi >= sbnumsyms {
                            return None;
                        }

                        let sbsyms_idi = self.get_image(idi, &sdnewsyms.images)?;

                        let rdxi = ids.iardx.decode(arith_decoder).unwrap_or(0);
                        let rdyi = ids.iardy.decode(arith_decoder).unwrap_or(0);
                        let mut grrd = GrrdProc::new();
                        grrd.grw = symwidth;
                        grrd.grh = hcheight;
                        grrd.grtemplate = self.sdrtemplate;
                        grrd.grreference = Some(sbsyms_idi.as_ref());
                        grrd.grreferencedx = rdxi;
                        grrd.grreferencedy = rdyi;
                        grrd.tpgron = false;
                        grrd.grat = self.sdrat;
                        bs = Some(grrd.decode(arith_decoder, gr_contexts)?);
                    }
                }
                sdnewsyms.set(nsymsdecoded, bs)?;
                nsymsdecoded += 1;
            }

            // Not in PDFium: see MAX_STALLED_ROUNDS.
            if nsymsdecoded == nsymsdecoded_before {
                stalled_rounds += 1;
                if stalled_rounds > MAX_STALLED_ROUNDS {
                    return None;
                }
            } else {
                stalled_rounds = 0;
            }
        }

        let mut exflags = vec![false; num_syms as usize];
        let mut curexflag = false;
        let mut exindex: u32 = 0;
        let mut num_ex_syms: u32 = 0;
        let mut stalled_rounds: u32 = 0;
        while exindex < num_syms {
            let exrunlength = iaex.decode(arith_decoder).unwrap_or(0) as u32;
            let new_ex_size = exindex.checked_add(exrunlength)?;
            if new_ex_size > num_syms {
                return None;
            }

            if curexflag {
                num_ex_syms += exrunlength;
            }
            exflags
                .get_mut(exindex as usize..new_ex_size as usize)?
                .fill(curexflag);
            exindex = new_ex_size;
            curexflag = !curexflag;

            // Not in PDFium: see MAX_STALLED_ROUNDS.
            if exrunlength == 0 {
                stalled_rounds += 1;
                if stalled_rounds > MAX_STALLED_ROUNDS {
                    return None;
                }
            } else {
                stalled_rounds = 0;
            }
        }
        if num_ex_syms > self.sdnumexsyms {
            return None;
        }

        Some(self.export_symbols(&exflags, sdnewsyms.images))
    }

    /// `DecodeHuffman`
    pub fn decode_huffman(
        &mut self,
        stream: &mut BitStream,
        _gb_contexts: &mut [ArithCtx],
        gr_contexts: &mut [ArithCtx],
    ) -> Option<Box<SymbolDict>> {
        // The caller sets every table the flags ask for; C++ dereferences
        // them unchecked.
        let sdhuffdh = self.sdhuffdh.clone()?;
        let sdhuffdw = self.sdhuffdw.clone()?;

        let num_syms = self.sdnuminsyms.wrapping_add(self.sdnumnewsyms);
        let mut sdnewsyms = NewSymbols::new(self.sdnumnewsyms);
        let mut sdnewsymwidths: Vec<u32> = Vec::new();
        if !self.sdrefagg {
            sdnewsymwidths.resize(self.sdnumnewsyms as usize, 0);
        }
        // C++ makes these anew for every aggregate symbol.
        let mut tables: Option<AggregateTables> = None;
        let mut hcheight: u32 = 0;
        let mut nsymsdecoded: u32 = 0;
        while nsymsdecoded < self.sdnumnewsyms {
            let hcdh = HuffmanDecoder::new(stream)
                .decode_a_value(&sdhuffdh)
                .value()?;

            hcheight = hcheight.wrapping_add(hcdh as u32);
            if (hcheight as i32) < 0 || (hcheight as i32) > JBIG2_MAX_IMAGE_SIZE {
                return None;
            }

            let mut symwidth: u32 = 0;
            let mut totwidth: u32 = 0;
            let hcfirstsym = nsymsdecoded;
            loop {
                let dw = match HuffmanDecoder::new(stream).decode_a_value(&sdhuffdw) {
                    HuffmanValue::Oob => break,
                    HuffmanValue::Error => return None,
                    HuffmanValue::Value(dw) => dw,
                };
                if nsymsdecoded >= self.sdnumnewsyms {
                    return None;
                }

                symwidth = symwidth.wrapping_add(dw as u32);
                if (symwidth as i32) < 0 || (symwidth as i32) > JBIG2_MAX_IMAGE_SIZE {
                    return None;
                }

                totwidth = totwidth.wrapping_add(symwidth);
                if hcheight == 0 || symwidth == 0 {
                    nsymsdecoded += 1;
                    continue;
                }
                if self.sdrefagg {
                    let refaggninst = HuffmanDecoder::new(stream)
                        .decode_a_value(self.sdhuffagginst.as_deref()?)
                        .value()? as u32;
                    let mut bs: Option<Image> = None;
                    if refaggninst > 1 {
                        let tables = tables.get_or_insert_with(AggregateTables::new);
                        let mut decoder = self.aggregate_trd_proc(
                            tables,
                            symwidth,
                            hcheight,
                            refaggninst,
                            nsymsdecoded,
                            &sdnewsyms.images,
                        )?;
                        let sbsymcodelen = ceil_log2(num_syms).max(1);
                        let sbsymcodes = vec![sbsymcodelen; decoder.sbnumsyms as usize];
                        decoder.sbsymcodes = HuffmanTable::new_from_prefix_lengths(&sbsymcodes);
                        bs = Some(decoder.decode_huffman(stream, gr_contexts)?);
                    } else if refaggninst == 1 {
                        let sbsymcodelen = ceil_log2(num_syms).max(1);
                        let idi = stream.read_n_bits(u32::from(sbsymcodelen))?;

                        let sbnumsyms = self.sdnuminsyms.wrapping_add(nsymsdecoded);
                        if idi >= sbnumsyms {
                            return None;
                        }

                        let sbsyms_idi = self.get_image(idi, &sdnewsyms.images)?;

                        let tables = tables.get_or_insert_with(AggregateTables::new);
                        let rdxi = HuffmanDecoder::new(stream)
                            .decode_a_value(&tables.sbhuffrd)
                            .value()?;
                        let rdyi = HuffmanDecoder::new(stream)
                            .decode_a_value(&tables.sbhuffrd)
                            .value()?;
                        let n_val = HuffmanDecoder::new(stream)
                            .decode_a_value(&tables.sbhuffrsize)
                            .value()?;
                        stream.align_byte();
                        let offset_before_grr = stream.get_offset();
                        let mut grrd = GrrdProc::new();
                        grrd.grw = symwidth;
                        grrd.grh = hcheight;
                        grrd.grtemplate = self.sdrtemplate;
                        grrd.grreference = Some(sbsyms_idi.as_ref());
                        grrd.grreferencedx = rdxi;
                        grrd.grreferencedy = rdyi;
                        grrd.tpgron = false;
                        grrd.grat = self.sdrat;
                        let refined = {
                            let mut arith_decoder = ArithDecoder::new(stream);
                            grrd.decode(&mut arith_decoder, gr_contexts)?
                        };

                        stream.align_byte();
                        stream.add_offset(2);
                        if n_val as u32 != stream.get_offset().wrapping_sub(offset_before_grr) {
                            return None;
                        }
                        bs = Some(refined);
                    }
                    sdnewsyms.set(nsymsdecoded, bs)?;
                }
                if !self.sdrefagg {
                    *sdnewsymwidths.get_mut(nsymsdecoded as usize)? = symwidth;
                }
                nsymsdecoded += 1;
            }
            if !self.sdrefagg {
                let bmsize = HuffmanDecoder::new(stream)
                    .decode_a_value(self.sdhuffbmsize.as_deref()?)
                    .value()? as u32;
                stream.align_byte();
                let mut bhc: Option<Image> = None;
                if bmsize == 0 {
                    if (totwidth as i32) > JBIG2_MAX_IMAGE_SIZE {
                        return None;
                    }

                    let stride = ceil_div_u32(totwidth, 8);
                    let safe_image_size = stride.checked_mul(hcheight)?;
                    if stream.get_byte_left() < safe_image_size {
                        return None;
                    }

                    let mut image = Image::new(totwidth as i32, hcheight as i32);
                    for i in 0..hcheight {
                        let row = stream.get_current_span(stride)?;
                        let line = image.get_line(i as i32);
                        // An image without data has no rows, and then there
                        // is nothing to copy either.
                        if let Some(dest) = image.line_span_mut(line).get_mut(..row.len()) {
                            dest.copy_from_slice(row);
                        } else if !row.is_empty() {
                            return None;
                        }
                        stream.add_offset(stride);
                    }
                    bhc = Some(image);
                } else {
                    let mut grd = GrdProc::new();
                    grd.mmr = true;
                    grd.gbw = totwidth;
                    grd.gbh = hcheight;
                    grd.start_decode_mmr(&mut bhc, stream);
                    stream.align_byte();
                }
                let Some(bhc) = bhc else {
                    continue;
                };

                let mut tmp: u32 = 0;
                for i in hcfirstsym..nsymsdecoded {
                    let width = *sdnewsymwidths.get(i as usize)?;
                    sdnewsyms.set(
                        i,
                        Some(bhc.sub_image(tmp as i32, 0, width as i32, hcheight as i32)),
                    )?;
                    tmp = tmp.wrapping_add(width);
                }
            }
        }

        let table = HuffmanTable::new_standard(1);
        let mut exflags = vec![false; num_syms as usize];
        let mut curexflag = false;
        let mut exindex: u32 = 0;
        let mut num_ex_syms: u32 = 0;
        while exindex < num_syms {
            let exrunlength = HuffmanDecoder::new(stream).decode_a_value(&table).value()? as u32;

            let new_ex_size = exindex.checked_add(exrunlength)?;
            if new_ex_size > num_syms {
                return None;
            }

            if curexflag {
                num_ex_syms += exrunlength;
            }

            exflags
                .get_mut(exindex as usize..new_ex_size as usize)?
                .fill(curexflag);
            exindex = new_ex_size;
            curexflag = !curexflag;
        }
        if num_ex_syms > self.sdnumexsyms {
            return None;
        }

        Some(self.export_symbols(&exflags, sdnewsyms.images))
    }

    /// `GetImage`: reads from `sdinsyms` if `i` is in bounds. Otherwise,
    /// reduces `i` by `sdnuminsyms` and reads from `new_syms` at the new
    /// index.
    fn get_image(&self, i: u32, new_syms: &[Option<Rc<Image>>]) -> Option<Rc<Image>> {
        if i < self.sdnuminsyms {
            self.sdinsyms.get(i as usize)?.clone()
        } else {
            new_syms.get((i - self.sdnuminsyms) as usize)?.clone()
        }
    }
}
