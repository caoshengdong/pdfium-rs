// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_linearized_header.cpp,
// cpdf_linearized_header.h

//! The dictionary at the start of a linearized file.

use fxcrt::safe_types::FileSize;

use crate::dictionary::Dictionary;
use crate::object::to_dictionary;
use crate::parser::MAX_OBJECT_NUMBER;
use crate::syntax_parser::{ParseType, SyntaxParser};

/// `kLinearizedHeaderOffset`
const LINEARIZED_HEADER_OFFSET: FileSize = 9;

/// `kMaxInt`
const MAX_INT: u32 = i32::MAX as u32;

/// `IsValidNumericDictionaryValue`: `unsigned` says whether the value is
/// read as a `uint32_t` (which a negative number is not) or as a
/// `FX_FILESIZE`.
fn is_valid_numeric_dictionary_value(
    dict: &Dictionary,
    key: &str,
    unsigned: bool,
    min_value: i32,
    must_exist: bool,
) -> bool {
    if !dict.key_exist(key) {
        return !must_exist;
    }
    let Some(num) = dict.get_number_for(key) else {
        return false;
    };
    if !num.is_integer() {
        return false;
    }
    let raw_value = num.get_integer();
    if unsigned && raw_value < 0 {
        return false;
    }
    raw_value >= min_value
}

/// `CPDF_LinearizedHeader`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinearizedHeader {
    file_size: FileSize,
    first_page_no: u32,
    main_xref_table_first_entry_offset: FileSize,
    page_count: u32,
    first_page_end_offset: FileSize,
    first_page_obj_num: u32,
    last_xref_offset: FileSize,
    hint_start: FileSize,
    hint_length: u32,
}

impl LinearizedHeader {
    /// `CPDF_LinearizedHeader::Parse`: the linearization dictionary, if the
    /// first object of the file is a valid one. The parser is left after
    /// the object.
    pub fn parse(parser: &SyntaxParser) -> Option<Box<LinearizedHeader>> {
        parser.set_pos(LINEARIZED_HEADER_OFFSET);

        let dict = to_dictionary(parser.get_indirect_object(None, ParseType::Loose))?;

        if !dict.key_exist("Linearized")
            || !is_valid_numeric_dictionary_value(&dict, "L", false, 1, true)
            || !is_valid_numeric_dictionary_value(&dict, "P", true, 0, false)
            || !is_valid_numeric_dictionary_value(&dict, "T", false, 1, true)
            || !is_valid_numeric_dictionary_value(&dict, "N", true, 1, true)
            || !is_valid_numeric_dictionary_value(&dict, "E", false, 1, true)
            || !is_valid_numeric_dictionary_value(&dict, "O", true, 1, true)
        {
            return None;
        }
        // Move parser to the start of the xref table for the documents first
        // page. (skpping endobj keyword)
        if parser.get_next_word().word != "endobj" {
            return None;
        }

        let result = Self::new(&dict, parser.get_pos());

        if !result.is_valid(parser.get_document_size()) {
            return None;
        }

        Some(Box::new(result))
    }

    /// `CPDF_LinearizedHeader(const CPDF_Dictionary* dict, FX_FILESIZE
    /// szLastXRefOffset)`
    pub(crate) fn new(dict: &Dictionary, last_xref_offset: FileSize) -> Self {
        let mut hint_start = 0;
        let mut hint_length = 0;
        if let Some(hint_stream_range) = dict.get_array_for("H") {
            let hint_stream_size = hint_stream_range.size();
            if hint_stream_size == 2 || hint_stream_size == 4 {
                hint_start = hint_stream_range.get_integer_at(0).max(0) as FileSize;
                if let Ok(length) = u32::try_from(hint_stream_range.get_integer_at(1)) {
                    hint_length = length;
                }
            }
        }
        LinearizedHeader {
            file_size: dict.get_integer_for("L") as FileSize,
            // Conversions as in C++, from `int`.
            first_page_no: dict.get_integer_for("P") as u32,
            main_xref_table_first_entry_offset: dict.get_integer_for("T") as FileSize,
            page_count: dict.get_integer_for("N") as u32,
            first_page_end_offset: dict.get_integer_for("E") as FileSize,
            first_page_obj_num: dict.get_integer_for("O") as u32,
            last_xref_offset,
            hint_start,
            hint_length,
        }
    }

    /// `IsLinearizedHeaderValid`
    fn is_valid(&self, document_size: FileSize) -> bool {
        self.get_file_size() == document_size
            && self.get_first_page_no() < MAX_INT
            && self.get_first_page_no() < self.get_page_count()
            && self.get_main_xref_table_first_entry_offset() < document_size
            && self.get_first_page_end_offset() < document_size
            && self.get_first_page_obj_num() <= MAX_OBJECT_NUMBER
            && self.get_last_xref_offset() < document_size
            && self.get_hint_start() < document_size
    }

    /// `GetFileSize`. Will only return values > 0.
    pub fn get_file_size(&self) -> FileSize {
        self.file_size
    }

    /// `GetFirstPageNo`
    pub fn get_first_page_no(&self) -> u32 {
        self.first_page_no
    }

    /// `GetMainXRefTableFirstEntryOffset`. Will only return values > 0.
    pub fn get_main_xref_table_first_entry_offset(&self) -> FileSize {
        self.main_xref_table_first_entry_offset
    }

    /// `GetPageCount`
    pub fn get_page_count(&self) -> u32 {
        self.page_count
    }

    /// `GetFirstPageEndOffset`. Will only return values > 0.
    pub fn get_first_page_end_offset(&self) -> FileSize {
        self.first_page_end_offset
    }

    /// `GetFirstPageObjNum`. Will only return values in the range [1,
    /// `CPDF_Parser::kMaxObjectNumber`].
    pub fn get_first_page_obj_num(&self) -> u32 {
        self.first_page_obj_num
    }

    /// `GetLastXRefOffset`. Will only return values > 0.
    pub fn get_last_xref_offset(&self) -> FileSize {
        self.last_xref_offset
    }

    /// `CPDF_LinearizedHeader::HasHintTable`
    pub fn has_hint_table(&self) -> bool {
        self.get_page_count() > 1 && self.get_hint_start() > 0 && self.get_hint_length() > 0
    }

    /// `GetHintStart`. Will only return values > 0.
    pub fn get_hint_start(&self) -> FileSize {
        self.hint_start
    }

    /// `GetHintLength`
    pub fn get_hint_length(&self) -> u32 {
        self.hint_length
    }
}
