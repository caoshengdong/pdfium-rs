// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_string.cpp, cpdf_string.h

//! String objects.
//!
//! The type is named [`String`] after `CPDF_String`; the crate exports it as
//! `PdfString`, so that Rust's `String` keeps its name where the crate is
//! used. In this file Rust's string is `std::string::String`.

use std::cell::RefCell;
use std::rc::Rc;

use fxcrt::ByteString;

use crate::decode::{pdf_decode_text, pdf_encode_string, pdf_encode_text, pdf_hex_encode_string};
use crate::object::{ObjectNumbers, impl_object_numbers};

/// `CPDF_String`
#[derive(Debug, Default)]
pub struct String {
    numbers: ObjectNumbers,
    data: RefCell<ByteString>,
    output_is_hex: bool,
}

impl_object_numbers!(String);

impl String {
    pub(crate) fn numbers(&self) -> &ObjectNumbers {
        &self.numbers
    }

    /// `CPDF_String(const ByteString& str)`
    pub fn new(str: ByteString) -> Rc<Self> {
        Rc::new(String {
            numbers: ObjectNumbers::default(),
            data: RefCell::new(str),
            output_is_hex: false,
        })
    }

    /// `CPDF_String(pdfium::span<const uint8_t> data, DataType is_hex)`: a
    /// string that was written in hexadecimal, and is written so again.
    pub fn from_hex_data(data: &[u8]) -> Rc<Self> {
        Rc::new(String {
            numbers: ObjectNumbers::default(),
            data: RefCell::new(ByteString::from(data)),
            output_is_hex: true,
        })
    }

    /// `CPDF_String(WideStringView str)`: the text in PDFDocEncoding, or in
    /// UTF-16BE where that cannot hold it.
    pub fn from_wide(str: &str) -> Rc<Self> {
        Self::new(pdf_encode_text(str))
    }

    /// `CPDF_String::Clone`
    pub(crate) fn deep_clone(&self) -> Rc<Self> {
        Rc::new(String {
            numbers: ObjectNumbers::default(),
            data: RefCell::new(self.data.borrow().clone()),
            output_is_hex: self.output_is_hex,
        })
    }

    /// `CPDF_String::GetString`
    pub fn get_string(&self) -> ByteString {
        self.data.borrow().clone()
    }

    /// `CPDF_String::SetString`
    pub fn set_string(&self, str: ByteString) {
        *self.data.borrow_mut() = str;
    }

    /// `CPDF_String::GetUnicodeText`
    pub fn get_unicode_text(&self) -> std::string::String {
        pdf_decode_text(self.data.borrow().as_bytes())
    }

    /// `CPDF_String::IsHex`
    #[inline]
    pub fn is_hex(&self) -> bool {
        self.output_is_hex
    }

    /// `CPDF_String::EncodeString`: the string as it is written in a file.
    pub fn encode_string(&self) -> ByteString {
        let data = self.data.borrow();
        if self.output_is_hex {
            pdf_hex_encode_string(data.as_bytes())
        } else {
            pdf_encode_string(data.as_bytes())
        }
    }
}
