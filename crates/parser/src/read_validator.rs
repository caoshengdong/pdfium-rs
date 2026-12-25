// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_read_validator.cpp,
// cpdf_read_validator.h

//! The file a parser reads, with a record of the reads that failed.

use std::cell::Cell;
use std::rc::Rc;

use fxcrt::safe_types::{FileSize, FxSafeFileSize};
use fxcrt::stream::SeekableReadStream;

/// `CPDF_ReadValidator`: a file, which remembers whether a read of it has
/// failed.
///
/// In PDFium it also knows which parts of a file that is being downloaded
/// are there (`FileAvail`) and asks for the others (`DownloadHints`). There
/// is no progressive loading here: all of the file is there, and
/// `has_unavailable_data` is only set together with `read_error`, as PDFium
/// sets it when a read fails.
pub struct ReadValidator {
    file_read: Rc<dyn SeekableReadStream>,
    read_error: Cell<bool>,
    has_unavailable_data: Cell<bool>,
    file_size: FileSize,
}

impl ReadValidator {
    /// `CPDF_ReadValidator(RetainPtr<IFX_SeekableReadStream> file_read,
    /// CPDF_DataAvail::FileAvail* file_avail)`, without a `file_avail`.
    pub fn new(file_read: Rc<dyn SeekableReadStream>) -> Rc<Self> {
        let file_size = file_read.get_size();
        Rc::new(ReadValidator {
            file_read,
            read_error: Cell::new(false),
            has_unavailable_data: Cell::new(false),
            file_size,
        })
    }

    /// `read_error`
    #[inline]
    pub fn read_error(&self) -> bool {
        self.read_error.get()
    }

    /// `has_unavailable_data`
    #[inline]
    pub fn has_unavailable_data(&self) -> bool {
        self.has_unavailable_data.get()
    }

    /// `has_read_problems`
    #[inline]
    pub fn has_read_problems(&self) -> bool {
        self.read_error() || self.has_unavailable_data()
    }

    /// `CPDF_ReadValidator::ResetErrors`
    pub fn reset_errors(&self) {
        self.read_error.set(false);
        self.has_unavailable_data.set(false);
    }

    /// `CPDF_ReadValidator::IsWholeFileAvailable`: always, here.
    pub fn is_whole_file_available(&self) -> bool {
        true
    }

    /// `CPDF_ReadValidator::CheckDataRangeAndRequestIfUnavailable`: whether
    /// the range can be read. Without progressive loading only a range whose
    /// end cannot be computed is refused.
    pub fn check_data_range_and_request_if_unavailable(
        &self,
        offset: FileSize,
        size: usize,
    ) -> bool {
        if offset > self.file_size {
            return true;
        }

        let mut end_segment_offset = FxSafeFileSize::new(offset);
        end_segment_offset += size;
        // Increase checked range to allow CPDF_SyntaxParser read whole
        // buffer.
        end_segment_offset += crate::stream::FILE_BUF_SIZE;
        end_segment_offset.is_valid()
    }

    /// `CPDF_ReadValidator::CheckWholeFileAndRequestIfUnavailable`: always
    /// true, here.
    pub fn check_whole_file_and_request_if_unavailable(&self) -> bool {
        true
    }
}

impl SeekableReadStream for ReadValidator {
    /// `CPDF_ReadValidator::GetSize`: the size the file had when the
    /// validator was made.
    fn get_size(&self) -> FileSize {
        self.file_size
    }

    /// `CPDF_ReadValidator::ReadBlockAtOffset`: reads that are out of the
    /// file fail without a record; a read that the file fails is recorded.
    fn read_block_at_offset(&self, buffer: &mut [u8], offset: FileSize) -> bool {
        if offset < 0 {
            return false;
        }

        let mut end_offset = FxSafeFileSize::new(offset);
        end_offset += buffer.len();
        match end_offset.value() {
            Some(end_offset) if end_offset <= self.file_size => {}
            _ => return false,
        }

        if self.file_read.read_block_at_offset(buffer, offset) {
            return true;
        }

        self.read_error.set(true);
        // `ScheduleDownload`
        self.has_unavailable_data.set(true);
        false
    }
}

/// `CPDF_ReadValidator::ScopedSession`: clears the record of failed reads
/// while it is alive, and puts back what was recorded before when it is
/// dropped, together with what was recorded meanwhile.
#[must_use]
pub struct ScopedSession {
    validator: Rc<ReadValidator>,
    saved_read_error: bool,
    saved_has_unavailable_data: bool,
}

impl ScopedSession {
    /// `ScopedSession(RetainPtr<CPDF_ReadValidator> validator)`
    pub fn new(validator: Rc<ReadValidator>) -> Self {
        let saved_read_error = validator.read_error.get();
        let saved_has_unavailable_data = validator.has_unavailable_data.get();
        validator.reset_errors();
        ScopedSession {
            validator,
            saved_read_error,
            saved_has_unavailable_data,
        }
    }
}

impl Drop for ScopedSession {
    fn drop(&mut self) {
        self.validator
            .read_error
            .set(self.validator.read_error.get() | self.saved_read_error);
        self.validator
            .has_unavailable_data
            .set(self.validator.has_unavailable_data.get() | self.saved_has_unavailable_data);
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/parser/cpdf_read_validator_unittest.cpp
    //
    // The tests of `FileAvail` and `DownloadHints` have nothing to test
    // here. What is kept is what the validator does with reads that fail.

    use fxcrt::stream::ReadOnlySpanStream;

    use super::*;
    use crate::test_support::InvalidSeekableReadStream;

    const TEST_DATA_SIZE: usize = 64 * 1024 - 467;

    #[test]
    fn read_validator_test_unavailable_data() {
        // Without a `FileAvail` all data is available: reads succeed and
        // nothing is recorded.
        let test_data = vec![0u8; TEST_DATA_SIZE];
        let file = Rc::new(ReadOnlySpanStream::new(test_data));
        let validator = ReadValidator::new(file);

        let mut read_buffer = vec![0u8; 100];
        assert!(validator.read_block_at_offset(&mut read_buffer, 5000));

        assert!(!validator.read_error());
        assert!(!validator.has_unavailable_data());
    }

    #[test]
    fn read_validator_test_read_error() {
        let file = Rc::new(InvalidSeekableReadStream::new(TEST_DATA_SIZE as FileSize));
        let validator = ReadValidator::new(file);

        const READ_BUFFER_SIZE: usize = 3 * 1000;
        let mut read_buffer = vec![0u8; READ_BUFFER_SIZE];

        assert!(!validator.read_block_at_offset(&mut read_buffer, 5000));
        assert!(validator.read_error());
        assert!(validator.has_unavailable_data());
    }

    #[test]
    fn read_validator_test_int_overflow() {
        let test_data = vec![0u8; TEST_DATA_SIZE];
        let file = Rc::new(ReadOnlySpanStream::new(test_data));
        let validator = ReadValidator::new(file);

        let mut read_buffer = vec![0u8; 100];

        // If we have int overflow, this is not read error, and is not
        // unavailable data. It is just error of input params.
        assert!(!validator.read_block_at_offset(&mut read_buffer, FileSize::MAX - 1));
        assert!(!validator.read_error());
        assert!(!validator.has_unavailable_data());

        assert!(!validator.read_block_at_offset(&mut read_buffer, FileSize::MAX - 100 + 1));
        assert!(!validator.read_error());
        assert!(!validator.has_unavailable_data());
    }

    #[test]
    fn read_validator_test_session() {
        let file = Rc::new(InvalidSeekableReadStream::new(TEST_DATA_SIZE as FileSize));
        let validator = ReadValidator::new(file);
        let mut read_buffer = vec![0u8; 100];

        {
            let _read_session = ScopedSession::new(Rc::clone(&validator));
            assert!(!validator.has_read_problems());

            assert!(!validator.read_block_at_offset(&mut read_buffer, 0));
            assert!(validator.has_read_problems());

            {
                let _read_subsession = ScopedSession::new(Rc::clone(&validator));
                // The read problems should be hidden.
                assert!(!validator.has_read_problems());
            }

            // The read problems should be restored.
            assert!(validator.has_read_problems());
        }

        // The problems of a session stay after it.
        assert!(validator.has_read_problems());
    }

    #[test]
    fn read_validator_test_session_reset() {
        let test_data = vec![0u8; TEST_DATA_SIZE];
        let file = Rc::new(ReadOnlySpanStream::new(test_data));
        let validator = ReadValidator::new(file);

        {
            let _read_session = ScopedSession::new(Rc::clone(&validator));
            assert!(!validator.has_read_problems());
            validator.reset_errors();
            assert!(!validator.has_read_problems());
        }
        assert!(!validator.has_read_problems());
    }
}
