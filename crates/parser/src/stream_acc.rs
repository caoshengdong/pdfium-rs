// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_stream_acc.cpp,
// cpdf_stream_acc.h

//! The data of a stream, decoded.

use std::rc::Rc;

use fdrm::crypt_sha1_generate;
use fxcrt::ByteString;
use fxcrt::stream::ReadOnlySpanStream;

use crate::decode::{get_decoder_array, pdf_data_decode};
use crate::dictionary::Dictionary;
use crate::stream::Stream;

/// `CPDF_StreamAcc`: reads the data of a stream and runs it through the
/// stream's filters.
///
/// ```
/// use fpdf_parser::{Dictionary, Name, Stream, StreamAcc};
///
/// let dict = Dictionary::new();
/// dict.set_for("Filter", Name::new("ASCIIHexDecode"));
/// let stream = Stream::from_data(b"48656C6C6F>".to_vec(), dict);
///
/// let mut acc = StreamAcc::new(stream);
/// acc.load_all_data_filtered();
/// assert_eq!(acc.get_span(), b"Hello");
/// assert!(acc.get_image_decoder().is_empty());
/// ```
///
/// The filters that give bytes are undone (ASCII85, ASCIIHex, RunLength,
/// Flate, LZW). At the first image filter (DCT, CCITTFax, JBIG2, JPX) the
/// decoding stops: [`get_span`](Self::get_span) is the data from there on,
/// [`get_image_decoder`](Self::get_image_decoder) names the filter and
/// [`get_image_param`](Self::get_image_param) is its parameters. With
/// [`load_all_data_image_acc`](Self::load_all_data_image_acc) a final Flate
/// or RunLength filter is left for the image decoder too.
///
/// In PDFium the object is reference counted and loaded through a non-const
/// method; here loading takes `&mut self`, and an accessor that is to be
/// shared goes into an `Rc` when it has been loaded.
#[derive(Debug)]
pub struct StreamAcc {
    image_decoder: ByteString,
    image_param: Option<Rc<Dictionary>>,
    stream: Option<Rc<Stream>>,
    data: Option<Rc<ReadOnlySpanStream>>,
}

impl StreamAcc {
    /// `CPDF_StreamAcc(RetainPtr<const CPDF_Stream> pStream)`. Without a
    /// stream there is no data.
    pub fn new(stream: impl Into<Option<Rc<Stream>>>) -> Self {
        StreamAcc {
            image_decoder: ByteString::new(),
            image_param: None,
            stream: stream.into(),
            data: None,
        }
    }

    /// `CPDF_StreamAcc::LoadAllData`
    fn load_all_data(&mut self, raw_access: bool, estimated_size: u32, image_acc: bool) {
        if raw_access {
            debug_assert!(estimated_size == 0);
            debug_assert!(!image_acc);
        }

        let Some(stream) = self.stream.clone() else {
            return;
        };

        let process_raw_data = raw_access || !stream.has_filter();
        if process_raw_data {
            self.process_raw_data(&stream);
        } else {
            self.process_filtered_data(&stream, estimated_size, image_acc);
        }
    }

    /// `CPDF_StreamAcc::LoadAllDataFiltered`: the decoded data.
    pub fn load_all_data_filtered(&mut self) {
        self.load_all_data(false, 0, false);
    }

    /// `CPDF_StreamAcc::LoadAllDataFilteredWithEstimatedSize`: the decoded
    /// data, with a guess at its size for the last filter.
    pub fn load_all_data_filtered_with_estimated_size(&mut self, estimated_size: u32) {
        self.load_all_data(false, estimated_size, false);
    }

    /// `CPDF_StreamAcc::LoadAllDataImageAcc`: the decoded data, for an
    /// image: a Flate or RunLength filter that is the last one is not undone
    /// but reported as the image decoder.
    pub fn load_all_data_image_acc(&mut self, estimated_size: u32) {
        self.load_all_data(false, estimated_size, true);
    }

    /// `CPDF_StreamAcc::LoadAllDataRaw`: the data as it is in the file.
    pub fn load_all_data_raw(&mut self) {
        self.load_all_data(true, 0, false);
    }

    /// `CPDF_StreamAcc::GetStream`
    pub fn get_stream(&self) -> Option<Rc<Stream>> {
        self.stream.clone()
    }

    /// `CPDF_StreamAcc::GetLength1ForTest`
    pub fn get_length1_for_test(&self) -> i32 {
        self.stream
            .as_ref()
            .map_or(0, |stream| stream.get_dict().get_integer_for("Length1"))
    }

    /// `CPDF_StreamAcc::GetImageParam`: the parameters of the image filter
    /// the decoding stopped at.
    pub fn get_image_param(&self) -> Option<Rc<Dictionary>> {
        self.image_param.clone()
    }

    /// `CPDF_StreamAcc::GetImageDecoder`: the name of the image filter the
    /// decoding stopped at, empty if all filters were undone.
    pub fn get_image_decoder(&self) -> ByteString {
        self.image_decoder.clone()
    }

    /// `CPDF_StreamAcc::GetSize`
    pub fn get_size(&self) -> u32 {
        // Truncation as in C++, where `size_t` is returned as `uint32_t`.
        self.get_span().len() as u32
    }

    /// `CPDF_StreamAcc::GetSpan`: the data that was loaded.
    pub fn get_span(&self) -> &[u8] {
        self.data.as_ref().map_or(&[], |data| data.span())
    }

    /// The data that was loaded, as a stream: what PDFium makes with
    /// `CFX_ReadOnlySpanStream(stream_acc->GetSpan())`.
    pub(crate) fn data_stream(&self) -> Rc<ReadOnlySpanStream> {
        match &self.data {
            Some(data) => Rc::clone(data),
            None => Rc::new(ReadOnlySpanStream::new(Vec::new())),
        }
    }

    /// `CPDF_StreamAcc::KeyForCache`
    pub fn key_for_cache(&self) -> u64 {
        self.stream
            .as_ref()
            .map_or(0, |stream| stream.key_for_cache())
    }

    /// `CPDF_StreamAcc::ComputeDigest`: the SHA-1 of the data.
    pub fn compute_digest(&self) -> [u8; 20] {
        crypt_sha1_generate(self.get_span())
    }

    /// `CPDF_StreamAcc::ProcessRawData`
    fn process_raw_data(&mut self, stream: &Stream) {
        self.data = stream.snapshot_data();
    }

    /// `CPDF_StreamAcc::ProcessFilteredData`
    fn process_filtered_data(&mut self, stream: &Stream, estimated_size: u32, image_acc: bool) {
        self.data = stream.snapshot_data();
        if self.data.is_none() {
            return;
        }

        let Some(decoder_array) = get_decoder_array(&stream.get_dict()) else {
            return;
        };
        if decoder_array.is_empty() {
            return;
        }

        let Some(result) =
            pdf_data_decode(self.get_span(), estimated_size, image_acc, &decoder_array)
        else {
            return;
        };

        self.image_decoder = result.image_encoding;
        self.image_param = result.image_params;

        if result.data.is_empty() {
            return;
        }

        self.data = Some(Rc::new(ReadOnlySpanStream::new(result.data)));
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/parser/cpdf_stream_acc_unittest.cpp

    use std::cell::RefCell;

    use fxcrt::safe_types::FileSize;
    use fxcrt::stream::SeekableReadStream;

    use super::*;
    use crate::object::{Name, Object, to_stream};
    use crate::test_support::InvalidSeekableReadStream;

    /// `MutableSeekableReadStream`
    struct MutableSeekableReadStream {
        data: RefCell<Vec<u8>>,
    }

    impl MutableSeekableReadStream {
        fn new(initial: &[u8]) -> Self {
            MutableSeekableReadStream {
                data: RefCell::new(initial.to_vec()),
            }
        }

        fn overwrite_byte(&self, index: usize, value: u8) {
            self.data.borrow_mut()[index] = value;
        }
    }

    impl SeekableReadStream for MutableSeekableReadStream {
        fn get_size(&self) -> FileSize {
            self.data.borrow().len() as FileSize
        }

        fn read_block_at_offset(&self, buffer: &mut [u8], offset: FileSize) -> bool {
            if buffer.is_empty() || offset < 0 {
                return false;
            }
            let data = self.data.borrow();
            let start = offset as usize;
            match start
                .checked_add(buffer.len())
                .and_then(|end| data.get(start..end))
            {
                Some(src) => {
                    buffer.copy_from_slice(src);
                    true
                }
                None => false,
            }
        }
    }

    /// What `FlateModule::Encode`, which is not ported, gives for
    /// "img_data".
    const ENCODED_IMG_DATA: [u8; 16] = [
        120, 156, 203, 204, 77, 143, 79, 73, 44, 73, 4, 0, 14, 140, 3, 55,
    ];
    /// The same for "hello".
    const ENCODED_HELLO: [u8; 13] = [120, 156, 203, 72, 205, 201, 201, 7, 0, 6, 44, 2, 21];

    #[test]
    fn stream_acc_test_read_raw_data_failed() {
        let stream = Stream::from_file(
            Rc::new(InvalidSeekableReadStream::new(1024)),
            Dictionary::new(),
        );
        let mut stream_acc = StreamAcc::new(stream);
        stream_acc.load_all_data_raw();
        assert!(stream_acc.get_span().is_empty());
    }

    // Regression test for crbug.com/1361849. Should not trigger dangling
    // pointer failure with UnownedPtr.
    #[test]
    fn stream_acc_test_data_stream_life_time() {
        const DATA: [u8; 3] = *b"abc";
        let stream = Stream::from_span(&DATA);
        let mut stream_acc = StreamAcc::new(Rc::clone(&stream));
        stream_acc.load_all_data_raw();
        drop(stream);
        assert_eq!(stream_acc.get_span(), DATA);
    }

    #[test]
    fn stream_acc_test_memory_stream_mutation_preserves_loaded_data() {
        let stream = Stream::from_span(b"abcd");
        let mut stream_acc = StreamAcc::new(Rc::clone(&stream));
        stream_acc.load_all_data_raw();

        stream.take_data(b"xy".to_vec());
        assert_eq!(stream_acc.get_span(), b"abcd");

        stream.set_data(b"123");
        assert_eq!(stream_acc.get_span(), b"abcd");
    }

    #[test]
    fn stream_acc_test_image_acc_flate_data_survives_stream_mutation() {
        let dict = Dictionary::new();
        dict.set_for("Subtype", Name::new("Image"));
        dict.set_for("Filter", Name::new("FlateDecode"));
        let stream = Stream::from_data(ENCODED_IMG_DATA.to_vec(), dict);

        let mut stream_acc = StreamAcc::new(Rc::clone(&stream));
        stream_acc.load_all_data_image_acc(0);
        assert_eq!(stream_acc.get_image_decoder(), "FlateDecode");
        assert_eq!(stream_acc.get_span(), ENCODED_IMG_DATA);

        stream.set_data_and_remove_filter(b"new");

        assert_eq!(stream_acc.get_image_decoder(), "FlateDecode");
        assert_eq!(stream_acc.get_span(), ENCODED_IMG_DATA);
    }

    #[test]
    fn stream_acc_test_filtered_data_survives_stream_mutation() {
        let dict = Dictionary::new();
        dict.set_for("Filter", Name::new("FlateDecode"));
        let stream = Stream::from_data(ENCODED_HELLO.to_vec(), dict);

        let mut stream_acc = StreamAcc::new(Rc::clone(&stream));
        stream_acc.load_all_data_filtered();
        assert_eq!(stream_acc.get_span(), b"hello");

        stream.take_data(b"z".to_vec());
        assert_eq!(stream_acc.get_span(), b"hello");
    }

    #[test]
    fn stream_acc_test_mutable_seekable_stream_snapshot_and_empty_read() {
        let backing = Rc::new(MutableSeekableReadStream::new(b"abc"));
        assert!(!backing.is_read_only_span_stream());

        let stream = Stream::from_file(backing.clone(), Dictionary::new());
        let mut stream_acc = StreamAcc::new(Rc::clone(&stream));
        stream_acc.load_all_data_raw();

        let cloned = to_stream(Some(Object::from(&stream).deep_clone())).unwrap();

        // Mutating the non-span backing stream must not affect `stream_acc`
        // or the cloned stream.
        backing.overwrite_byte(0, b'z');
        assert_eq!(stream_acc.get_span(), b"abc");

        let mut clone_acc = StreamAcc::new(cloned);
        clone_acc.load_all_data_raw();
        assert_eq!(clone_acc.get_span(), b"abc");

        let empty_file_stream = Stream::from_file(
            Rc::new(InvalidSeekableReadStream::new(0)),
            Dictionary::new(),
        );
        let mut empty_acc = StreamAcc::new(empty_file_stream);
        empty_acc.load_all_data_raw();
        assert!(empty_acc.get_span().is_empty());
    }
}
