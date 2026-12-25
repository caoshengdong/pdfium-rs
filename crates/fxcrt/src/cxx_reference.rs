// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! For the tests of `unicode` and `codepage`: the lines of
//! `data/unicode_cxx_reference.txt`, which a program compiled from PDFium's
//! own sources printed, and the checksum they use. The lines are described
//! in `tools/gen_unicode.py`, which writes the file.

const REFERENCE: &str = include_str!("../data/unicode_cxx_reference.txt");

/// The lines of the reference that begin with the word `kind`.
pub(crate) fn reference(kind: &str) -> Vec<&'static str> {
    let lines: Vec<&str> = REFERENCE
        .lines()
        .filter(|line| line.split(' ').next() == Some(kind))
        .collect();
    assert!(!lines.is_empty(), "no {kind} lines in the reference");
    lines
}

/// FNV-1a, 64 bit, as in `tools/pdfium_tables.py`.
pub(crate) struct Fnv(pub(crate) u64);

impl Fnv {
    pub(crate) fn new() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    pub(crate) fn byte(&mut self, b: u8) {
        self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }

    pub(crate) fn word(&mut self, v: u16) {
        v.to_le_bytes().into_iter().for_each(|b| self.byte(b));
    }

    pub(crate) fn dword(&mut self, v: u32) {
        v.to_le_bytes().into_iter().for_each(|b| self.byte(b));
    }

    /// The checksum of 16 bit values, little-endian.
    pub(crate) fn of_words(words: impl IntoIterator<Item = u16>) -> u64 {
        let mut fnv = Fnv::new();
        words.into_iter().for_each(|v| fnv.word(v));
        fnv.0
    }
}
