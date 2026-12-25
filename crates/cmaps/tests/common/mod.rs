// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! What the tests that compare with generated files share.

#![allow(dead_code)]

use cmaps::Charset;

/// FNV-1a, 64 bit: the checksum of `tools/pdfium_tables.py` and of the C++
/// programs of `tools/verify_data_cxx.py`.
pub struct Fnv(pub u64);

impl Fnv {
    pub fn new() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    pub fn byte(&mut self, b: u8) {
        self.0 = (self.0 ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }

    pub fn word(&mut self, v: u16) {
        for b in v.to_le_bytes() {
            self.byte(b);
        }
    }

    pub fn dword(&mut self, v: u32) {
        for b in v.to_le_bytes() {
            self.byte(b);
        }
    }

    pub fn words(values: impl IntoIterator<Item = u16>) -> u64 {
        let mut fnv = Fnv::new();
        for v in values {
            fnv.word(v);
        }
        fnv.0
    }
}

/// The character collection with the given name of a PDFium directory.
pub fn charset(ordering: &str) -> Charset {
    Charset::ALL
        .into_iter()
        .find(|charset| charset.ordering() == ordering)
        .unwrap_or_else(|| panic!("unknown character collection {ordering}"))
}

/// The lines of a generated file that are not comments, split into fields.
pub fn lines(text: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
    text.lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| line.split_whitespace().collect())
}
