// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcodec/jbig2/jbig2_segment.cpp, jbig2_segment.h

use std::rc::Rc;

use crate::huffman_table::HuffmanTable;
use crate::image::Image;
use crate::pattern_dict::PatternDict;
use crate::symbol_dict::SymbolDict;

/// `JBig2_SegmentState`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SegmentState {
    #[default]
    HeaderUnparsed,
    DataUnparsed,
    ParseComplete,
    Paused,
    Error,
}

/// `JBig2_ResultType`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResultType {
    #[default]
    VoidPointer = 0,
    ImagePointer,
    SymbolDictPointer,
    PatternDictPointer,
    HuffmanTablePointer,
}

/// The `flags_` union of `CJBig2_Segment`: the segment header flags byte and
/// its bit fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SegmentFlags {
    /// `flags_.c`
    pub c: u8,
}

impl SegmentFlags {
    /// `flags_.s.type`
    pub fn segment_type(self) -> u8 {
        self.c & 0x3f
    }

    /// `flags_.s.page_association_size`
    pub fn page_association_size(self) -> bool {
        self.c & 0x40 != 0
    }

    /// `flags_.s.deferred_non_retain`
    pub fn deferred_non_retain(self) -> bool {
        self.c & 0x80 != 0
    }
}

/// `CJBig2_Segment`: a segment header and what decoding the segment left
/// behind for later segments to refer to. The results are shared (`Rc`)
/// where C++ lets the decoder of a later segment point at them.
#[derive(Debug, Default)]
pub struct Segment {
    pub number: u32,
    pub flags: SegmentFlags,
    pub referred_to_segment_count: i32,
    pub referred_to_segment_numbers: Vec<u32>,
    pub page_association: u32,
    pub data_length: u32,
    pub header_length: u32,
    pub data_offset: u32,
    pub key: u64,
    pub state: SegmentState,
    pub result_type: ResultType,
    pub symbol_dict: Option<Box<SymbolDict>>,
    pub pattern_dict: Option<Rc<PatternDict>>,
    pub image: Option<Rc<Image>>,
    pub huffman_table: Option<Rc<HuffmanTable>>,
}

impl Segment {
    pub fn new() -> Self {
        Self::default()
    }
}
