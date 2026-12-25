// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_stream.cpp, cpdf_stream.h

//! Stream objects.
//!
//! Left out: `SetDataFromStringstream` and
//! `SetDataFromStringstreamAndRemoveFilter` (pass the bytes to
//! [`Stream::set_data`] or [`Stream::set_data_and_remove_filter`]), and
//! `WriteTo`.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use fxcrt::stream::{ReadOnlySpanStream, SeekableReadStream};

use crate::decode::pdf_decode_text;
use crate::dictionary::Dictionary;
use crate::object::{Number, Object, ObjectNumbers, impl_object_numbers, rc_addr};
use crate::stream_acc::StreamAcc;

/// `CPDF_Stream::kFileBufSize`
pub const FILE_BUF_SIZE: i32 = 512;

/// `CPDF_Stream`: a dictionary and data, which is as it is in the file
/// (encoded, and decrypted if the file is encrypted). [`StreamAcc`] decodes
/// it.
pub struct Stream {
    numbers: ObjectNumbers,
    data: RefCell<Rc<dyn SeekableReadStream>>,
    dict: RefCell<Rc<Dictionary>>,
}

impl_object_numbers!(Stream);

impl std::fmt::Debug for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stream")
            .field("dict", &self.get_dict())
            .field("raw_size", &self.get_raw_size())
            .finish()
    }
}

/// `pdfium::checked_cast<int>` of a size. PDFium aborts when the size does
/// not fit; a stream of 2 GiB cannot come out of the parser, and here its
/// /Length would be the largest `int`.
fn length_for_dict(size: i64) -> i32 {
    i32::try_from(size).unwrap_or(if size < 0 { 0 } else { i32::MAX })
}

impl Stream {
    pub(crate) fn numbers(&self) -> &ObjectNumbers {
        &self.numbers
    }

    /// `CPDF_Stream(RetainPtr<CPDF_Dictionary> dict)`: empty data, and
    /// /Length set to 0 in `dict`, which must be an inline object (PDFium
    /// `CHECK`s it).
    pub fn new(dict: Rc<Dictionary>) -> Rc<Self> {
        Self::from_data(Vec::new(), dict)
    }

    /// `CPDF_Stream(pdfium::span<const uint8_t> span)`: a copy of `span`,
    /// and a new dictionary with the /Length set.
    pub fn from_span(span: &[u8]) -> Rc<Self> {
        Self::from_data(span.to_vec(), Dictionary::new())
    }

    /// `CPDF_Stream(RetainPtr<IFX_SeekableReadStream> file,
    /// RetainPtr<CPDF_Dictionary> dict)`: the data is read from `file` when
    /// it is asked for. `dict` has its /Length set to the size of `file`.
    pub fn from_file(file: Rc<dyn SeekableReadStream>, dict: Rc<Dictionary>) -> Rc<Self> {
        assert!(dict.is_inline());
        let size = file.get_size();
        let stream = Rc::new(Stream {
            numbers: ObjectNumbers::default(),
            data: RefCell::new(file),
            dict: RefCell::new(dict),
        });
        stream.set_length_in_dict(length_for_dict(size));
        stream
    }

    /// `CPDF_Stream(DataVector<uint8_t> data, RetainPtr<CPDF_Dictionary>
    /// dict)`: takes `data`.
    pub fn from_data(data: Vec<u8>, dict: Rc<Dictionary>) -> Rc<Self> {
        Self::from_file(Rc::new(ReadOnlySpanStream::new(data)), dict)
    }

    /// `CPDF_Stream::GetDictInternal` (`CPDF_Object::GetDict`): the
    /// dictionary of the stream.
    pub fn get_dict(&self) -> Rc<Dictionary> {
        Rc::clone(&self.dict.borrow())
    }

    /// `CPDF_Stream::InitStreamFromFile`: the data of `file`, and a new
    /// dictionary.
    pub fn init_stream_from_file(&self, file: Rc<dyn SeekableReadStream>) {
        let size = length_for_dict(file.get_size());
        *self.data.borrow_mut() = file;
        *self.dict.borrow_mut() = Dictionary::new();
        self.set_length_in_dict(size);
    }

    /// `CPDF_Stream::CloneNonCyclic`
    pub(crate) fn clone_non_cyclic(
        self: &Rc<Self>,
        direct: bool,
        visited: &mut HashSet<usize>,
    ) -> Rc<Stream> {
        visited.insert(rc_addr(self));
        let dict = self.get_dict();
        // PDFium would dereference a null dictionary here if the stream's
        // own dictionary were on the way to the stream; the copy gets an
        // empty one.
        let new_dict = if visited.contains(&rc_addr(&dict)) {
            Dictionary::new()
        } else {
            dict.clone_non_cyclic(direct, visited)
        };
        match self.snapshot_data() {
            None => Stream::new(new_dict),
            Some(snapshot) => Stream::from_file(snapshot, new_dict),
        }
    }

    /// `CPDF_Stream::SetDataAndRemoveFilter`: sets the data and removes
    /// /Filter and /DecodeParms from the dictionary.
    pub fn set_data_and_remove_filter(&self, data: &[u8]) {
        self.set_data(data);
        let dict = self.get_dict();
        dict.remove_for("Filter");
        dict.remove_for("DecodeParms");
    }

    /// `CPDF_Stream::SetData`: a copy of `data`.
    pub fn set_data(&self, data: &[u8]) {
        self.take_data(data.to_vec());
    }

    /// `CPDF_Stream::TakeData`
    pub fn take_data(&self, data: Vec<u8>) {
        let size = length_for_dict(data.len() as i64);
        *self.data.borrow_mut() = Rc::new(ReadOnlySpanStream::new(data));
        self.set_length_in_dict(size);
    }

    /// `CPDF_Stream::SnapshotData`: all the data of the stream, read-only.
    /// `None` if the stream is empty or cannot be read.
    pub fn snapshot_data(&self) -> Option<Rc<ReadOnlySpanStream>> {
        let data = Rc::clone(&self.data.borrow());
        let size = data.get_size();
        if size <= 0 {
            return None;
        }

        if data.is_read_only_span_stream() {
            return data.as_read_only_span_stream();
        }

        let mut result = vec![0u8; usize::try_from(size).ok()?];
        if !data.read_block_at_offset(&mut result, 0) {
            return None;
        }
        Some(Rc::new(ReadOnlySpanStream::new(result)))
    }

    /// `CPDF_Stream::HasFilter`
    pub fn has_filter(&self) -> bool {
        self.get_dict().key_exist("Filter")
    }

    /// `CPDF_Stream::GetUnicodeText`: the decoded data as text.
    pub fn get_unicode_text(self: &Rc<Self>) -> String {
        let mut acc = StreamAcc::new(Rc::clone(self));
        acc.load_all_data_filtered();
        pdf_decode_text(acc.get_span())
    }

    /// `CPDF_Stream::GetRawSize`: the size of the data as it is in the file.
    pub fn get_raw_size(&self) -> usize {
        usize::try_from(self.data.borrow().get_size()).unwrap_or(0)
    }

    /// `CPDF_Object::KeyForCache`, for a stream.
    pub fn key_for_cache(self: &Rc<Self>) -> u64 {
        Object::Stream(Rc::clone(self)).key_for_cache()
    }

    /// `CPDF_Stream::SetLengthInDict`
    fn set_length_in_dict(&self, length: i32) {
        self.get_dict().set_for("Length", Number::new_int(length));
    }
}
