// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/fx_stream.cpp, fx_stream.h,
// cfx_read_only_span_stream.cpp, cfx_read_only_span_stream.h,
// cfx_read_only_container_stream.h, cfx_fileaccess_stream.cpp,
// cfx_fileaccess_stream.h, cfx_fileaccess_posix.cpp

//! Streams a document is read through.
//!
//! PDFium shares a stream by reference count and calls it through non-const
//! methods. Here a stream is shared as `Rc<dyn SeekableReadStream>` and its
//! methods take `&self`; an implementation that has a position keeps it in a
//! `Cell` or `RefCell`.
//!
//! Left out: the write side (`IFX_WriteStream`, `IFX_ArchiveStream`,
//! `IFX_SeekableWriteStream`, `IFX_SeekableStream`), which only saving
//! needs, and with it the writing half of `CFX_FileAccessStream`; the
//! memory-mapped `CFX_ReadOnlyMappedDataBytesStream`.

use std::cell::RefCell;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::rc::Rc;

pub use crate::safe_types::FileSize;

/// `IFX_SeekableReadStream` (with `IFX_StreamWithSize`): bytes that can be
/// read at any offset.
pub trait SeekableReadStream {
    /// `GetSize`: the number of bytes in the stream.
    fn get_size(&self) -> FileSize;

    /// `IsEOF`
    fn is_eof(&self) -> bool {
        false
    }

    /// `GetPosition`
    fn get_position(&self) -> FileSize {
        0
    }

    /// `IsReadOnlySpanStream`: whether this is a [`ReadOnlySpanStream`],
    /// whose bytes are all in memory.
    fn is_read_only_span_stream(&self) -> bool {
        false
    }

    /// The cast PDFium does after `IsReadOnlySpanStream` has returned true
    /// (`RetainPtr::As<CFX_ReadOnlySpanStream>`): this stream as a
    /// [`ReadOnlySpanStream`], if it is one.
    fn as_read_only_span_stream(self: Rc<Self>) -> Option<Rc<ReadOnlySpanStream>> {
        None
    }

    /// `ReadBlockAtOffset`: fills `buffer` with the bytes at `offset`.
    /// Returns false when that cannot be done; an empty buffer cannot be
    /// read into.
    ///
    /// The stream decides what a read that goes past its end does: a
    /// [`ReadOnlySpanStream`] fails, a [`FileAccessStream`] reads what there
    /// is.
    #[must_use]
    fn read_block_at_offset(&self, buffer: &mut [u8], offset: FileSize) -> bool;
}

/// `CFX_ReadOnlySpanStream` and `CFX_ReadOnlyContainerStream`: a stream over
/// bytes in memory.
///
/// In PDFium the span stream borrows its bytes and the container streams own
/// them. A stream that is shared by reference count cannot borrow, so this
/// one always owns its bytes, in whatever holds them: a `Vec<u8>`, a
/// `ByteString`, an `Rc<[u8]>`, a `&'static [u8]`.
pub struct ReadOnlySpanStream {
    data: Box<dyn AsRef<[u8]>>,
}

impl ReadOnlySpanStream {
    /// `CFX_ReadOnlySpanStream(pdfium::span<const uint8_t> span)` and
    /// `CFX_ReadOnlyContainerStream(Container data)`
    pub fn new(data: impl AsRef<[u8]> + 'static) -> Self {
        ReadOnlySpanStream {
            data: Box::new(data),
        }
    }

    /// `span`: all the bytes of the stream.
    pub fn span(&self) -> &[u8] {
        (*self.data).as_ref()
    }
}

impl std::fmt::Debug for ReadOnlySpanStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadOnlySpanStream")
            .field("size", &self.span().len())
            .finish()
    }
}

impl SeekableReadStream for ReadOnlySpanStream {
    fn get_size(&self) -> FileSize {
        // `pdfium::checked_cast<FX_FILESIZE>`; a slice is never longer than
        // `isize::MAX` bytes.
        FileSize::try_from(self.span().len()).unwrap_or(FileSize::MAX)
    }

    fn is_read_only_span_stream(&self) -> bool {
        true
    }

    fn as_read_only_span_stream(self: Rc<Self>) -> Option<Rc<ReadOnlySpanStream>> {
        Some(self)
    }

    fn read_block_at_offset(&self, buffer: &mut [u8], offset: FileSize) -> bool {
        if buffer.is_empty() || offset < 0 {
            return false;
        }
        let span = self.span();
        let Ok(offset) = usize::try_from(offset) else {
            return false;
        };
        // `FX_SAFE_SIZE_T pos = buffer.size(); pos += offset;`
        let Some(pos) = buffer.len().checked_add(offset) else {
            return false;
        };
        if pos > span.len() {
            return false;
        }
        buffer.copy_from_slice(&span[offset..pos]);
        true
    }
}

/// `CFX_FileAccessStream` over `CFX_FileAccess_Posix`: a stream over a file
/// that is open for reading.
#[derive(Debug)]
pub struct FileAccessStream {
    file: RefCell<File>,
}

impl FileAccessStream {
    /// `CFX_FileAccessStream::CreateFromFilename`: opens a file for reading.
    /// PDFium returns null when the file cannot be opened.
    pub fn create_from_filename(filename: impl AsRef<Path>) -> std::io::Result<Self> {
        Ok(Self::from_file(File::open(filename)?))
    }

    /// A stream over a file that is already open.
    pub fn from_file(file: File) -> Self {
        FileAccessStream {
            file: RefCell::new(file),
        }
    }
}

impl SeekableReadStream for FileAccessStream {
    /// `CFX_FileAccess_Posix::GetSize`: the size `fstat` reports, or 0 when
    /// it fails.
    fn get_size(&self) -> FileSize {
        self.file
            .borrow()
            .metadata()
            .ok()
            .and_then(|metadata| FileSize::try_from(metadata.len()).ok())
            .unwrap_or(0)
    }

    fn is_eof(&self) -> bool {
        self.get_position() >= self.get_size()
    }

    /// `CFX_FileAccess_Posix::GetPosition`: where the last read ended, or -1
    /// when the position cannot be told.
    fn get_position(&self) -> FileSize {
        self.file
            .borrow_mut()
            .stream_position()
            .ok()
            .and_then(|position| FileSize::try_from(position).ok())
            .unwrap_or(-1)
    }

    /// `CFX_FileAccessStream::ReadBlockAtOffset` (`ReadPos`): seeks and
    /// reads once. As in PDFium the result is true when any bytes were read,
    /// also when they were fewer than the buffer holds; the rest of the
    /// buffer is then left as it was.
    fn read_block_at_offset(&self, buffer: &mut [u8], offset: FileSize) -> bool {
        if offset >= self.get_size() {
            return false;
        }
        // `lseek` fails for a negative offset.
        let Ok(position) = u64::try_from(offset) else {
            return false;
        };
        let mut file = self.file.borrow_mut();
        if file.seek(SeekFrom::Start(position)).is_err() {
            return false;
        }
        // `spanread`: nothing is read into an empty buffer.
        if buffer.is_empty() {
            return false;
        }
        matches!(file.read(buffer), Ok(bytes_read) if bytes_read > 0)
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/cfx_read_only_container_stream_unittest.cpp
    // and cfx_fileaccess_stream_unittest.cpp, as far as they are about
    // reading. The file tests of the original use a fake file that can be
    // written through the stream; these use a real file.

    use super::*;
    use crate::bytestring::ByteString;

    #[test]
    fn cfx_read_only_container_stream_test_from_data_vector() {
        let data: Vec<u8> = vec![b'a', b'b', b'c', b'd'];
        let stream = Rc::new(ReadOnlySpanStream::new(data));
        assert_eq!(4, stream.get_size());
        assert!(stream.is_read_only_span_stream());

        let mut buffer = [0u8; 2];
        assert!(stream.read_block_at_offset(&mut buffer, 1));
        assert_eq!([b'b', b'c'], buffer);
        assert_eq!(b"abcd", stream.span());
    }

    // The original's `FromFixedSizeDataVector`, with the other containers a
    // stream can own.
    #[test]
    fn cfx_read_only_container_stream_test_from_other_containers() {
        let from_box = ReadOnlySpanStream::new(Box::<[u8]>::from(*b"efgh"));
        assert_eq!(4, from_box.get_size());
        let mut buffer = [0u8; 2];
        assert!(from_box.read_block_at_offset(&mut buffer, 2));
        assert_eq!([b'g', b'h'], buffer);
        assert_eq!(b"efgh", from_box.span());

        let from_byte_string = ReadOnlySpanStream::new(ByteString::from("efgh"));
        assert_eq!(b"efgh", from_byte_string.span());

        let from_static = ReadOnlySpanStream::new(b"efgh".as_slice());
        assert_eq!(b"efgh", from_static.span());

        let shared: Rc<[u8]> = Rc::from(*b"efgh");
        let from_shared = ReadOnlySpanStream::new(Rc::clone(&shared));
        assert_eq!(b"efgh", from_shared.span());
        assert_eq!(2, Rc::strong_count(&shared));
    }

    #[test]
    fn cfx_read_only_container_stream_test_out_of_bounds_read() {
        let data: Vec<u8> = vec![b'a', b'b', b'c'];
        let stream = ReadOnlySpanStream::new(data);

        let mut buffer = [0u8; 2];
        assert!(!stream.read_block_at_offset(&mut buffer, 2));
        assert!(!stream.read_block_at_offset(&mut buffer, 3));
        assert!(!stream.read_block_at_offset(&mut buffer, 4));

        // Not in PDFium: the other ways a read fails, and the defaults.
        assert!(!stream.read_block_at_offset(&mut buffer, -1));
        assert!(!stream.read_block_at_offset(&mut buffer, FileSize::MAX));
        assert!(!stream.read_block_at_offset(&mut [], 0));
        assert!(stream.read_block_at_offset(&mut buffer, 1));
        assert_eq!([b'b', b'c'], buffer);
        assert!(!stream.is_eof());
        assert_eq!(0, stream.get_position());
    }

    // Not in PDFium, where this is a cast.
    #[test]
    fn stream_as_read_only_span_stream() {
        let stream: Rc<dyn SeekableReadStream> = Rc::new(ReadOnlySpanStream::new(vec![1u8, 2, 3]));
        assert!(stream.is_read_only_span_stream());
        let span_stream = Rc::clone(&stream)
            .as_read_only_span_stream()
            .expect("a span stream");
        assert_eq!([1u8, 2, 3], span_stream.span());
        assert_eq!(2, Rc::strong_count(&stream));
    }

    /// A file in the temporary directory that is removed when dropped.
    struct TemporaryFile(std::path::PathBuf);

    impl TemporaryFile {
        fn new(name: &str, contents: &[u8]) -> Self {
            let path =
                std::env::temp_dir().join(format!("pdfium-rs-fxcrt-{}-{name}", std::process::id()));
            std::fs::write(&path, contents).expect("temporary file");
            TemporaryFile(path)
        }
    }

    impl Drop for TemporaryFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn cfx_file_access_stream_test_create_from_non_existent_filename() {
        let stream = FileAccessStream::create_from_filename("non_existent_file_path.dat");
        assert!(stream.is_err());
    }

    #[test]
    fn cfx_file_access_stream_test_operations() {
        let empty = TemporaryFile::new("empty.dat", b"");
        let stream = FileAccessStream::create_from_filename(&empty.0).expect("stream");
        assert_eq!(0, stream.get_size());
        assert_eq!(0, stream.get_position());
        assert!(stream.is_eof());
        let mut read_buf = [0u8; 2];
        assert!(!stream.read_block_at_offset(&mut read_buf, 0));

        let file = TemporaryFile::new("abcd.dat", b"abcd");
        let stream: Rc<dyn SeekableReadStream> =
            Rc::new(FileAccessStream::create_from_filename(&file.0).expect("stream"));
        assert_eq!(4, stream.get_size());
        assert_eq!(0, stream.get_position());
        assert!(!stream.is_eof());
        assert!(!stream.is_read_only_span_stream());
        assert!(Rc::clone(&stream).as_read_only_span_stream().is_none());

        assert!(stream.read_block_at_offset(&mut read_buf, 1));
        assert_eq!([b'b', b'c'], read_buf);
        assert_eq!(3, stream.get_position());
        assert!(!stream.is_eof());

        assert!(!stream.read_block_at_offset(&mut read_buf, 10));
        assert!(!stream.read_block_at_offset(&mut read_buf, 4));
        assert!(!stream.read_block_at_offset(&mut read_buf, -1));
        assert!(!stream.read_block_at_offset(&mut [], 0));

        // A read that reaches the end of the file gives what there is.
        let mut read_buf = [b'-'; 4];
        assert!(stream.read_block_at_offset(&mut read_buf, 2));
        assert_eq!(*b"cd--", read_buf);
        assert_eq!(4, stream.get_position());
        assert!(stream.is_eof());

        let mut whole = [0u8; 4];
        assert!(stream.read_block_at_offset(&mut whole, 0));
        assert_eq!(*b"abcd", whole);
    }
}
