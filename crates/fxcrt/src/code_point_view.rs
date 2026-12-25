// Copyright 2023 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxcrt/code_point_view.cpp, code_point_view.h

//! Decoding of UTF-16 code units into code points.
//!
//! In PDFium `CodePointView` iterates over a `WideStringView`, whose
//! `wchar_t` units may be UTF-16 (Windows) or UTF-32. Here wide strings are
//! Rust `String`s, which need no such view (`str::chars` is the equivalent),
//! so this type works on UTF-16 code units, where it is still needed: text
//! strings read from a PDF.

use crate::utf16::{SurrogatePair, is_high_surrogate, is_low_surrogate};

/// `pdfium::CodePointView`: iterates over the code points of UTF-16 code
/// units. A surrogate that is not part of a pair is passed through as it is,
/// which is why the items are `u32` and not `char`.
#[derive(Debug, Clone)]
pub struct CodePointView<'a> {
    backing: &'a [u16],
}

impl<'a> CodePointView<'a> {
    #[inline]
    pub fn new(backing: &'a [u16]) -> Self {
        Self { backing }
    }

    /// The code points as a `String`, with U+FFFD in place of each unpaired
    /// surrogate. (Not in PDFium, where a wide string can hold a lone
    /// surrogate.)
    pub fn to_string_lossy(self) -> String {
        self.map(|code_point| char::from_u32(code_point).unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    }
}

impl Iterator for CodePointView<'_> {
    type Item = u32;

    /// `CodePointView::Iterator::Decode`
    fn next(&mut self) -> Option<u32> {
        let (&first, mut rest) = self.backing.split_first()?;
        let mut code_point = first as u32;
        if is_high_surrogate(code_point)
            && let Some((&low, after)) = rest.split_first()
            && is_low_surrogate(low as u32)
        {
            code_point = SurrogatePair::new(first, low).to_code_point();
            rest = after;
        }
        self.backing = rest;
        Some(code_point)
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/code_point_view_unittest.cpp

    use super::*;

    fn materialize(units: &[u16]) -> Vec<u32> {
        CodePointView::new(units).collect()
    }

    fn u16s(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn u32s(s: &str) -> Vec<u32> {
        s.chars().map(|c| c as u32).collect()
    }

    #[test]
    fn code_point_view_test_empty() {
        assert_eq!(Vec::<u32>::new(), materialize(&[]));
    }

    #[test]
    fn code_point_view_test_basic() {
        assert_eq!(
            u32s("(\u{80}\u{ffff})"),
            materialize(&u16s("(\u{80}\u{ffff})"))
        );
    }

    #[test]
    fn code_point_view_test_supplementary() {
        assert_eq!(u32s("(\u{1f3a8})"), materialize(&u16s("(\u{1f3a8})")));
    }

    #[test]
    fn code_point_view_test_unpaired_high_surrogate() {
        assert_eq!(vec![0xd800], materialize(&[0xd800]));
    }

    #[test]
    fn code_point_view_test_unpaired_low_surrogate() {
        assert_eq!(vec![0xdc00], materialize(&[0xdc00]));
    }

    #[test]
    fn code_point_view_test_surrogate_error_recovery() {
        let open = '(' as u16;
        let close = ')' as u16;
        assert_eq!(
            vec![0x28, 0xd800, 0x29],
            materialize(&[open, 0xd800, close]),
            "High"
        );
        assert_eq!(
            vec![0x28, 0xdc00, 0x29],
            materialize(&[open, 0xdc00, close]),
            "Low"
        );
        assert_eq!(
            vec![0x28, 0xd800, 0x1f3a8, 0x29],
            materialize(&[open, 0xd800, 0xd83c, 0xdfa8, close]),
            "High-high"
        );
        assert_eq!(
            vec![0x28, 0x1f3a8, 0xdc00, 0x29],
            materialize(&[open, 0xd83c, 0xdfa8, 0xdc00, close]),
            "Low-low"
        );
    }

    // Not in PDFium.
    #[test]
    fn to_string_lossy() {
        assert_eq!(
            "(\u{fffd}\u{1f3a8})",
            CodePointView::new(&['(' as u16, 0xd800, 0xd83c, 0xdfa8, ')' as u16]).to_string_lossy()
        );
    }
}
