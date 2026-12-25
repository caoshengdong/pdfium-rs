// Copyright 2024 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxcodec/data_and_bytes_consumed.cpp,
// data_and_bytes_consumed.h

//! What a whole-buffer decode returns.

/// `fxcodec::DataAndBytesConsumed`: decoded data, and how much of the source
/// it took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataAndBytesConsumed {
    /// The decoded bytes. On a failed decode this is what was decoded before
    /// the failure, which may be nothing.
    pub data: Vec<u8>,
    /// The number of source bytes consumed, or `u32::MAX` (PDFium's
    /// `FX_INVALID_OFFSET`) if the decode failed.
    pub bytes_consumed: u32,
}

impl DataAndBytesConsumed {
    /// `DataAndBytesConsumed::DataAndBytesConsumed(data, bytes_consumed)`
    pub fn new(data: Vec<u8>, bytes_consumed: u32) -> Self {
        Self {
            data,
            bytes_consumed,
        }
    }
}
