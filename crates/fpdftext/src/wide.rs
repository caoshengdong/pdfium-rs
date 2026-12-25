// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Strings of `wchar_t`s of 32 bits: what `WideString` is in PDFium where the
//! text of a page is concerned. They can hold surrogates and other values that
//! are no `char`, so they are slices and vectors of `u32` here.

use fxcrt::bidi::BidiString;
use fxcrt::extension::{fxsys_iswalnum, fxsys_iswalpha, fxsys_towlower};
use fxcrt::unicode;
use fxcrt::utf16::{SurrogatePair, is_high_surrogate, is_low_surrogate, is_supplementary};

/// The string of a Rust string: one entry for each `char`.
pub(crate) fn from_str(str: &str) -> Vec<u32> {
    str.chars().map(u32::from).collect()
}

/// The Rust string: a surrogate pair is one `char`, and what is no `char` is
/// U+FFFD.
pub(crate) fn to_string(wide: &[u32]) -> String {
    let mut result = String::with_capacity(wide.len());
    let mut units = wide.iter().copied().peekable();
    while let Some(unit) = units.next() {
        let mut code_point = unit;
        if is_high_surrogate(unit)
            && let Some(low) = units.next_if(|&next| is_low_surrogate(next))
        {
            code_point = SurrogatePair::new(unit as u16, low as u16).to_code_point();
        }
        result.push(char::from_u32(code_point).unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    result
}

/// `WideString::ToUCS2LE`, without the terminator and as numbers: characters
/// above the Basic Multilingual Plane are left out, and the two halves of a
/// surrogate pair, which are entries of their own, stay.
pub(crate) fn to_ucs2(wide: &[u32]) -> Vec<u16> {
    wide.iter()
        .filter(|&&wc| !is_supplementary(wc))
        .map(|&wc| wc as u16)
        .collect()
}

/// `WideString::MakeLower`: it stops at the first NUL.
pub(crate) fn make_lower(wide: &mut [u32]) {
    for wc in wide.iter_mut().take_while(|wc| **wc != 0) {
        *wc = char::from_u32(*wc).map_or(*wc, |c| u32::from(fxsys_towlower(c)));
    }
}

/// `WideString::Find`: the first occurrence of `sub` at `start` or after it.
pub(crate) fn find(wide: &[u32], sub: &[u32], start: usize) -> Option<usize> {
    let (&first, rest) = sub.split_first()?;
    let mut at = start;
    loop {
        let tail = wide.get(at..)?;
        at += tail.iter().position(|&wc| wc == first)?;
        if wide.get(at + 1..)?.starts_with(rest) {
            return Some(at);
        }
        at += 1;
    }
}

/// `WideString::Substr`: empty if the range is not all in the string.
pub(crate) fn substr(wide: &[u32], first: usize, count: usize) -> &[u32] {
    first
        .checked_add(count)
        .and_then(|end| wide.get(first..end))
        .unwrap_or(&[])
}

/// `CFX_BidiString`, whose segments count the entries of `wide`.
pub(crate) fn bidi_string(wide: &[u32]) -> BidiString {
    // Surrogates and whatever is above U+FFFF have the class ON.
    const OTHER_NEUTRAL: char = '\u{10000}';
    let str: String = wide
        .iter()
        .map(|&wc| char::from_u32(wc).unwrap_or(OTHER_NEUTRAL))
        .collect();
    BidiString::new(&str, true)
}

/// `pdfium::unicode::GetMirrorChar`. Surrogates have no mirror.
pub(crate) fn get_mirror_char(wc: u32) -> u32 {
    char::from_u32(wc).map_or(wc, |c| u32::from(unicode::get_mirror_char(c)))
}

/// `FXSYS_iswalpha`
pub(crate) fn iswalpha(wc: u32) -> bool {
    char::from_u32(wc).is_some_and(fxsys_iswalpha)
}

/// `FXSYS_iswalnum`
pub(crate) fn iswalnum(wc: u32) -> bool {
    char::from_u32(wc).is_some_and(fxsys_iswalnum)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fxcrt::bidi::Direction;

    #[test]
    fn strings() {
        // The halves of a pair are two entries.
        let wide = [0x41, 0xd83d, 0xde00, 0xd83d, 0x1f600, 0xffff_ffff];
        assert_eq!(to_string(&wide), "A\u{1f600}\u{fffd}\u{1f600}\u{fffd}");
        assert_eq!(to_ucs2(&wide), [0x41, 0xd83d, 0xde00, 0xd83d, 0xffff]);
        assert_eq!(from_str("A\u{1f600}"), [0x41, 0x1f600]);

        let mut wide = [0x41, 0xd83d, 0x130, 0, 0x41];
        make_lower(&mut wide);
        assert_eq!(wide, [0x61, 0xd83d, 0x69, 0, 0x41]);
    }

    #[test]
    fn find_and_substr() {
        let text = from_str("abababc");
        assert_eq!(find(&text, &from_str("abc"), 0), Some(4));
        assert_eq!(find(&text, &from_str("ab"), 1), Some(2));
        assert_eq!(find(&text, &from_str("c"), 6), Some(6));
        assert_eq!(find(&text, &from_str("c"), 7), None);
        assert_eq!(find(&text, &from_str("cd"), 0), None);
        assert_eq!(find(&text, &[], 0), None);
        assert_eq!(substr(&text, 5, 2), from_str("bc"));
        assert_eq!(substr(&text, 5, 3), []);
        assert_eq!(substr(&text, 5, usize::MAX), []);
    }

    #[test]
    fn surrogates_are_neutral() {
        let bidi = bidi_string(&[0x5d0, 0xd83d, 0xde00, 0x5d0]);
        let segments: Vec<_> = bidi.iter().map(|s| (s.count, s.direction)).collect();
        use Direction::{Neutral, Right};
        assert_eq!(
            segments,
            [(1, Right), (2, Neutral), (1, Right), (0, Neutral)]
        );
        assert_eq!(get_mirror_char(0xd83d), 0xd83d);
        assert_eq!(get_mirror_char(0x28), 0x29);
    }
}
