// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! How the tables are kept: as the bytes of a file, read a word at a time.

/// A table of 16-bit numbers: a `const uint16_t[]` of PDFium.
///
/// The numbers are compiled in as the bytes of a file, two to a number,
/// little-endian, and decoded when they are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WordTable {
    bytes: &'static [u8],
}

impl WordTable {
    pub(crate) const fn new(bytes: &'static [u8]) -> Self {
        Self { bytes }
    }

    /// The table as it is stored: two bytes to a word, little-endian.
    pub(crate) const fn bytes(&self) -> &'static [u8] {
        self.bytes
    }

    /// The number of words.
    pub const fn len(&self) -> usize {
        self.bytes.len() / 2
    }

    /// Whether the table has no words.
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The word at `index`, if the table is that long.
    pub fn get(&self, index: usize) -> Option<u16> {
        let at = index.checked_mul(2)?;
        let pair = self.bytes.get(at..at.checked_add(2)?)?;
        Some(u16::from_le_bytes([pair[0], pair[1]]))
    }

    /// The words in order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = u16> + 'static {
        self.bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
    }
}
