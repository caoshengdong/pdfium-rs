// Copyright 2018 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: testing/invalid_seekable_read_stream.h

//! What the tests of several modules need.

use fxcrt::safe_types::FileSize;
use fxcrt::stream::SeekableReadStream;

/// `InvalidSeekableReadStream`: a stream that fails every read.
pub(crate) struct InvalidSeekableReadStream {
    data_size: FileSize,
}

impl InvalidSeekableReadStream {
    pub(crate) fn new(data_size: FileSize) -> Self {
        InvalidSeekableReadStream { data_size }
    }
}

impl SeekableReadStream for InvalidSeekableReadStream {
    fn get_size(&self) -> FileSize {
        self.data_size
    }

    fn read_block_at_offset(&self, _buffer: &mut [u8], _offset: FileSize) -> bool {
        false
    }
}

/// `PathService::GetTestFilePath`: the path of a file in `tests/resources`.
pub(crate) fn test_file_path(name: &str) -> String {
    format!("{}/tests/resources/{name}", env!("CARGO_MANIFEST_DIR"))
}

/// What `EmbedderTest::OpenDocumentWithPassword` does, as far as this crate
/// goes: `FPDF_LoadDocument`.
pub(crate) fn open_document_with_password(
    name: &str,
    password: &[u8],
) -> Result<std::rc::Rc<crate::Document>, crate::ParseError> {
    let file = fxcrt::stream::FileAccessStream::create_from_filename(test_file_path(name))
        .map_err(|_| crate::ParseError::File)?;
    let doc = crate::Document::new(None, None);
    doc.load_doc(std::rc::Rc::new(file), &fxcrt::ByteString::from(password))?;
    Ok(doc)
}

/// `EmbedderTest::OpenDocument`
pub(crate) fn open_document(name: &str) -> Result<std::rc::Rc<crate::Document>, crate::ParseError> {
    open_document_with_password(name, b"")
}

/// The decoded content of a page: its /Contents stream, or the streams of
/// its /Contents array one after another. `None` if the page does not exist.
pub(crate) fn page_content(doc: &crate::Document, page_index: i32) -> Option<Vec<u8>> {
    let page = doc.get_page_dictionary(page_index)?;
    let mut streams = Vec::new();
    match page.get_direct_object_for("Contents") {
        Some(crate::Object::Stream(stream)) => streams.push(stream),
        Some(crate::Object::Array(array)) => {
            for i in 0..array.size() {
                streams.extend(array.get_stream_at(i));
            }
        }
        _ => {}
    }
    let mut content = Vec::new();
    for stream in streams {
        let mut acc = crate::StreamAcc::new(stream);
        acc.load_all_data_filtered();
        content.extend_from_slice(acc.get_span());
    }
    Some(content)
}

/// Reads all that a document has: the pages, every indirect object and what
/// is in it, and the decoded data of every stream. For the tests that open
/// damaged files, which have nothing to compare but must come to an end.
pub(crate) fn read_through(doc: &crate::Document) {
    let page_count = doc.get_page_count();
    for i in 0..page_count.min(100) {
        if let Some(page) = doc.get_page_dictionary(i) {
            let _ = doc.get_page_index(page.get_obj_num());
            let _ = crate::get_page_attr(&page, "Resources");
        }
    }
    let last_obj_num = doc
        .get_parser()
        .map_or(0, |parser| parser.get_last_obj_num());
    for objnum in 1..=last_obj_num.min(1000) {
        let Some(object) = doc.get_or_parse_indirect_object(objnum) else {
            continue;
        };
        let mut walker = crate::ObjectWalker::new(object);
        while let Some(child) = walker.get_next() {
            if let crate::Object::Stream(stream) = child {
                let mut acc = crate::StreamAcc::new(stream);
                acc.load_all_data_filtered();
                let _ = acc.get_span().len();
            }
        }
    }
    let _ = doc.get_user_permissions(true);
}

/// Opens a file that is in memory.
pub(crate) fn open_bytes(
    data: Vec<u8>,
    password: &[u8],
) -> Result<std::rc::Rc<crate::Document>, crate::ParseError> {
    let doc = crate::Document::new(None, None);
    doc.load_doc(
        std::rc::Rc::new(fxcrt::stream::ReadOnlySpanStream::new(data)),
        &fxcrt::ByteString::from(password),
    )?;
    Ok(doc)
}

/// The numbers of the tests that damage files: the same ones every time.
pub(crate) struct TestRandom(pub u64);

impl TestRandom {
    /// A number below `bound`.
    pub(crate) fn below(&mut self, bound: usize) -> usize {
        // xorshift64
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound.max(1) as u64) as usize
    }
}
