// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/widestring.cpp, widestring.h, and the wide
// string parts of string_template.cpp and string_view_template.h

//! Wide strings.
//!
//! PDFium's `WideString` is a Rust `String` and `WideStringView` is `&str`.
//! The methods of `WideString` that `String` does not have, or has with
//! another meaning, are the functions of this module, named after the C++
//! methods, with the string as their first argument.
//!
//! Two things differ from C++:
//!
//! * A `WideString` can hold any `wchar_t`, a `String` only Unicode scalar
//!   values. Where a conversion in PDFium would give a surrogate that is not
//!   part of a pair, here it gives U+FFFD. The functions concerned say so.
//! * Positions and lengths in PDFium count `wchar_t`s, which on Linux and
//!   macOS are code points. The functions here that take or return positions
//!   ([`get_length`], [`substr`], [`first`], [`last`]) count `char`s, not
//!   bytes.
//!
//! What `str` and `String` already do the same way is not repeated: `IsEmpty`
//! (`is_empty`), `IsASCII` (`is_ascii`), comparison and ordering (by code
//! point), `operator+`. `StringToInt`, `StringToFloat` and `Split` for wide
//! strings are in [`crate::string`].
//!
//! Left out: `Format` and `FormatV` (use `format!`), `GetBuffer` and
//! `ReleaseBuffer`, and the Windows forms of `FromDefANSI` and `ToDefANSI`.

use crate::bytestring::ByteString;
use crate::code_point_view::CodePointView;
use crate::extension::{fxsys_towlower, fxsys_towupper};
use crate::string::{fx_utf8_encode, fx_utf16_encode, wide_string_to_int};
use crate::system::fxsys_wcsicmp;
use crate::utf16::{MAXIMUM_SUPPLEMENTARY_CODE_POINT, is_supplementary};

/// `kWideTrimChars`: what `TrimWhitespace` removes.
pub const WIDE_TRIM_CHARS: &[char] = &['\x09', '\x0a', '\x0b', '\x0c', '\x0d', '\x20'];

/// `AppendCodePointToWideString`. A code point above U+10FFFF is dropped, as
/// in PDFium. A surrogate, which PDFium appends as it is, becomes U+FFFD.
fn append_code_point_to_wide_string(code_point: u32, buffer: &mut String) {
    if code_point > MAXIMUM_SUPPLEMENTARY_CODE_POINT {
        // Invalid code point above U+10FFFF.
        return;
    }
    buffer.push(char::from_u32(code_point).unwrap_or(char::REPLACEMENT_CHARACTER));
}

/// `WideString::FromUTF8` (`UTF8Decode`): decodes UTF-8 the way PDFium does,
/// which is not the way `String::from_utf8_lossy` does.
///
/// Bytes that cannot start or continue a sequence are skipped without a
/// replacement character, a sequence that is cut short is dropped, overlong
/// forms are accepted, and code points above U+10FFFF are dropped.
///
/// Differs from PDFium: a surrogate encoded in UTF-8 (`ED A0 80` and the
/// like) becomes U+FFFD, since a `String` cannot hold it. PDFium keeps it as
/// a `wchar_t`.
pub fn from_utf8(str: &[u8]) -> String {
    let mut buffer = String::new();
    let mut remaining = 0;
    let mut code_point: u32 = 0;
    for &code_unit in str {
        if code_unit < 0x80 {
            remaining = 0;
            append_code_point_to_wide_string(code_unit as u32, &mut buffer);
        } else if code_unit < 0xc0 {
            if remaining > 0 {
                remaining -= 1;
                code_point = (code_point << 6) | (code_unit & 0x3f) as u32;
                if remaining == 0 {
                    append_code_point_to_wide_string(code_point, &mut buffer);
                }
            }
        } else if code_unit < 0xe0 {
            remaining = 1;
            code_point = (code_unit & 0x1f) as u32;
        } else if code_unit < 0xf0 {
            remaining = 2;
            code_point = (code_unit & 0x0f) as u32;
        } else if code_unit < 0xf8 {
            remaining = 3;
            code_point = (code_unit & 0x07) as u32;
        } else {
            remaining = 0;
        }
    }
    buffer
}

/// `WideString::ToUTF8` (`FX_UTF8Encode`)
pub fn to_utf8(str: &str) -> ByteString {
    fx_utf8_encode(str)
}

/// `FuseSurrogates`, for a `String`.
fn from_utf16_units(units: &[u16]) -> String {
    CodePointView::new(units).to_string_lossy()
}

/// `WideString::FromUTF16LE`: decodes UTF-16, little-endian. A byte left
/// over at the end is ignored.
///
/// Differs from PDFium: a surrogate that is not part of a pair becomes
/// U+FFFD, since a `String` cannot hold it. PDFium keeps it as a `wchar_t`.
pub fn from_utf16le(data: &[u8]) -> String {
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .collect();
    from_utf16_units(&units)
}

/// `WideString::FromUTF16BE`: decodes UTF-16, big-endian. A byte left over
/// at the end is ignored.
///
/// Differs from PDFium: a surrogate that is not part of a pair becomes
/// U+FFFD, since a `String` cannot hold it. PDFium keeps it as a `wchar_t`.
pub fn from_utf16be(data: &[u8]) -> String {
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_be_bytes(pair))
        .collect();
    from_utf16_units(&units)
}

/// `WideString::ToUTF16LE`: the string in UTF-16, little-endian, followed by
/// the two zero bytes of a terminator, which are part of the result.
pub fn to_utf16le(str: &str) -> ByteString {
    let utf16 = fx_utf16_encode(str);
    let mut result = Vec::with_capacity(utf16.len() * 2 + 2);
    for c in utf16 {
        result.extend_from_slice(&c.to_le_bytes());
    }
    result.extend_from_slice(&[0, 0]);
    ByteString::from(result)
}

/// `WideString::ToUCS2LE`: as [`to_utf16le`], but characters above the Basic
/// Multilingual Plane are left out.
pub fn to_ucs2le(str: &str) -> ByteString {
    let mut result = Vec::with_capacity(str.len() * 2 + 2);
    for wc in str.chars() {
        if is_supplementary(wc as u32) {
            continue;
        }
        result.extend_from_slice(&(wc as u32 as u16).to_le_bytes());
    }
    result.extend_from_slice(&[0, 0]);
    ByteString::from(result)
}

/// `WideString::FromASCII`: each byte, without its high bit, as a character.
pub fn from_ascii(bstr: &[u8]) -> String {
    bstr.iter().map(|&c| char::from(c & 0x7f)).collect()
}

/// `WideString::FromLatin1`: each byte as the character with that code
/// point.
pub fn from_latin1(bstr: &[u8]) -> String {
    bstr.iter().map(|&c| char::from(c)).collect()
}

/// `WideString::FromDefANSI`, as it is on Linux and macOS
/// (`FX_MultiByteToWideChar` without a system code page): the same as
/// [`from_latin1`].
pub fn from_def_ansi(bstr: &[u8]) -> String {
    from_latin1(bstr)
}

/// `WideString::ToASCII`: the low seven bits of each character.
pub fn to_ascii(str: &str) -> ByteString {
    str.chars().map(|wc| (wc as u32 & 0x7f) as u8).collect()
}

/// `WideString::ToLatin1`: the low eight bits of each character.
pub fn to_latin1(str: &str) -> ByteString {
    str.chars().map(|wc| (wc as u32 & 0xff) as u8).collect()
}

/// `WideString::ToDefANSI`, as it is on Linux and macOS
/// (`FX_WideCharToMultiByte` without a system code page): the characters
/// below U+0100 as bytes; the others are left out.
pub fn to_def_ansi(str: &str) -> ByteString {
    str.chars()
        .filter(|&wc| (wc as u32) < 0x100)
        .map(|wc| wc as u32 as u8)
        .collect()
}

/// `WideString::EncodeEntities`: replaces the characters `&<>'"` with HTML
/// entities.
pub fn encode_entities(str: &str) -> String {
    str.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\'', "&apos;")
        .replace('"', "&quot;")
}

/// `WideString::FormatInteger`: the number in decimal.
pub fn format_integer(i: i32) -> String {
    i.to_string()
}

/// `WideString::GetLength`: the number of characters.
pub fn get_length(str: &str) -> usize {
    str.chars().count()
}

/// `WideString::Substr(size_t first, size_t count)`: `count` characters from
/// the character `first`. Out of range arguments give an empty string; the
/// count is not clamped.
pub fn substr(str: &str, first: usize, count: usize) -> &str {
    let length = get_length(str);
    if first >= length {
        return "";
    }
    if count == 0 || count > length {
        return "";
    }
    // `!IsValidIndex(first + count - 1)`
    match first.checked_add(count) {
        Some(end) if end <= length => {}
        _ => return "",
    }
    let mut indices = str.char_indices().map(|(index, _)| index);
    let start = indices.nth(first).unwrap_or(str.len());
    // `count` is at least 1 here.
    let end = indices.nth(count - 1).unwrap_or(str.len());
    &str[start..end]
}

/// `WideString::Substr(size_t offset)`: the string from the character
/// `offset` on.
pub fn substr_from(str: &str, offset: usize) -> &str {
    // Unsigned underflow is well-defined and out-of-range is handled by
    // substr().
    substr(str, offset, get_length(str).wrapping_sub(offset))
}

/// `WideString::First`: the first `count` characters, or an empty string
/// when there are fewer.
pub fn first(str: &str, count: usize) -> &str {
    substr(str, 0, count)
}

/// `WideString::Last`: the last `count` characters, or an empty string when
/// there are fewer.
pub fn last(str: &str, count: usize) -> &str {
    // Unsigned underflow is well-defined and out-of-range is handled by
    // substr().
    substr(str, get_length(str).wrapping_sub(count), count)
}

/// `WideString::CompareNoCase` (`FXSYS_wcsicmp`): compares by the simple
/// upper-case mapping of the characters. The result is negative, zero or
/// positive; a NUL character ends a string, as it does in C.
pub fn compare_no_case(str1: &str, str2: &str) -> i32 {
    fxsys_wcsicmp(str1, str2)
}

/// Maps the characters up to the first NUL, where the C functions stop.
fn map_until_nul(str: &mut String, map: impl Fn(char) -> char) {
    let mut seen_nul = false;
    *str = str
        .chars()
        .map(|c| {
            seen_nul |= c == '\0';
            if seen_nul { c } else { map(c) }
        })
        .collect();
}

/// `WideString::MakeLower` (`FXSYS_wcslwr`): each character to lower case by
/// its simple mapping. As the C function does, it stops at the first NUL.
pub fn make_lower(str: &mut String) {
    map_until_nul(str, fxsys_towlower);
}

/// `WideString::MakeUpper` (`FXSYS_wcsupr`): each character to upper case by
/// its simple mapping. As the C function does, it stops at the first NUL.
pub fn make_upper(str: &mut String) {
    map_until_nul(str, fxsys_towupper);
}

/// `Trim(T ch)` and `Trim(StringView targets)`: removes the characters that
/// are in `targets` from both ends.
pub fn trim(str: &mut String, targets: &[char]) {
    trim_front(str, targets);
    trim_back(str, targets);
}

/// `TrimFront(T ch)` and `TrimFront(StringView targets)`
pub fn trim_front(str: &mut String, targets: &[char]) {
    let pos = str.len() - str.trim_start_matches(targets).len();
    str.drain(..pos);
}

/// `TrimBack(T ch)` and `TrimBack(StringView targets)`
pub fn trim_back(str: &mut String, targets: &[char]) {
    let pos = str.trim_end_matches(targets).len();
    str.truncate(pos);
}

/// `WideString::TrimWhitespace`: removes tab, line feed, vertical tab, form
/// feed, carriage return and space from both ends.
pub fn trim_whitespace(str: &mut String) {
    trim_whitespace_back(str);
    trim_whitespace_front(str);
}

/// `WideString::TrimWhitespaceFront`
pub fn trim_whitespace_front(str: &mut String) {
    trim_front(str, WIDE_TRIM_CHARS);
}

/// `WideString::TrimWhitespaceBack`
pub fn trim_whitespace_back(str: &mut String) {
    trim_back(str, WIDE_TRIM_CHARS);
}

/// `WideStringView::TrimmedRight`: the string without the characters `ch` at
/// its end.
pub fn trimmed_right(str: &str, ch: char) -> &str {
    str.trim_end_matches(ch)
}

/// `WideString::GetInteger` (`StringToInt`): the integer at the start of the
/// string, after any spaces and signs, or 0.
pub fn get_integer(str: &str) -> i32 {
    wide_string_to_int(str)
}

/// `WideString::EqualsASCII`: equal to `that`, and all ASCII.
pub fn equals_ascii(str: &str, that: &[u8]) -> bool {
    // An ASCII string has as many bytes as characters.
    str.is_ascii() && str.as_bytes() == that
}

/// `WideString::EqualsASCIINoCase`: equal to `that` when the case of ASCII
/// letters is ignored, and all ASCII.
pub fn equals_ascii_no_case(str: &str, that: &[u8]) -> bool {
    str.is_ascii() && str.as_bytes().eq_ignore_ascii_case(that)
}

/// `FX_HashCode_GetW`
pub fn fx_hash_code_get_w(str: &str) -> u32 {
    str.chars().fold(0u32, |hash, c| {
        hash.wrapping_mul(1313).wrapping_add(c as u32)
    })
}

/// `FX_HashCode_GetLoweredW`: with each character in lower case.
pub fn fx_hash_code_get_lowered_w(str: &str) -> u32 {
    str.chars().fold(0u32, |hash, c| {
        hash.wrapping_mul(1313)
            .wrapping_add(fxsys_towlower(c) as u32)
    })
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/widestring_unittest.cpp, the tests of
    // what this module has. The tests of construction, comparison,
    // concatenation, searching and iteration would test `String`.

    use super::*;
    use crate::bytestring::{fx_hash_code_get_as_if_w, fx_hash_code_get_lowered_as_if_w};

    #[test]
    fn wide_string_one_arg_substr() {
        let fred = "FRED";
        assert_eq!("FRED", substr_from(fred, 0));
        assert_eq!("RED", substr_from(fred, 1));
        assert_eq!("ED", substr_from(fred, 2));
        assert_eq!("D", substr_from(fred, 3));
        assert_eq!("", substr_from(fred, 4));

        let empty = "";
        assert_eq!("", substr_from(empty, 0));
        assert_eq!("", substr_from(empty, 1));
    }

    #[test]
    fn wide_string_two_arg_substr() {
        let fred = "FRED";
        assert_eq!("", substr(fred, 0, 0));
        assert_eq!("", substr(fred, 3, 0));
        assert_eq!("FRED", substr(fred, 0, 4));
        assert_eq!("RED", substr(fred, 1, 3));
        assert_eq!("ED", substr(fred, 2, 2));
        assert_eq!("D", substr(fred, 3, 1));
        assert_eq!("F", substr(fred, 0, 1));
        assert_eq!("R", substr(fred, 1, 1));
        assert_eq!("E", substr(fred, 2, 1));
        assert_eq!("D", substr(fred, 3, 1));
        assert_eq!("FR", substr(fred, 0, 2));
        assert_eq!("FRED", substr(fred, 0, 4));
        assert_eq!("", substr(fred, 0, 10));

        assert_eq!("RED", substr(fred, 1, 3));
        assert_eq!("", substr(fred, 4, 1));

        let empty = "";
        assert_eq!("", substr(empty, 0, 0));

        // Not in PDFium: positions count characters, not bytes.
        let wide = "a\u{e9}\u{4e2d}\u{1f3a8}z";
        assert_eq!(5, get_length(wide));
        assert_eq!("\u{e9}\u{4e2d}", substr(wide, 1, 2));
        assert_eq!("\u{1f3a8}z", substr_from(wide, 3));
        assert_eq!("a\u{e9}", first(wide, 2));
        assert_eq!("\u{1f3a8}z", last(wide, 2));
        assert_eq!(wide, substr(wide, 0, 5));
        assert_eq!("", substr(wide, 0, 6));
        assert_eq!("", substr(wide, usize::MAX, usize::MAX));
    }

    #[test]
    fn wide_string_first() {
        let fred = "FRED";
        assert_eq!("", first(fred, 0));
        assert_eq!("F", first(fred, 1));
        assert_eq!("FR", first(fred, 2));
        assert_eq!("FRE", first(fred, 3));
        assert_eq!("FRED", first(fred, 4));

        assert_eq!("", first(fred, 5));

        let empty = "";
        assert_eq!("", first(empty, 0));
        assert_eq!("", first(empty, 1));
    }

    #[test]
    fn wide_string_last() {
        let fred = "FRED";
        assert_eq!("", last(fred, 0));
        assert_eq!("D", last(fred, 1));
        assert_eq!("ED", last(fred, 2));
        assert_eq!("RED", last(fred, 3));
        assert_eq!("FRED", last(fred, 4));

        assert_eq!("", last(fred, 5));

        let empty = "";
        assert_eq!("", last(empty, 0));
        assert_eq!("", last(empty, 1));
    }

    #[test]
    fn wide_string_upper_lower() {
        let mut fred = String::from("F-Re.42D");
        make_lower(&mut fred);
        assert_eq!("f-re.42d", fred);
        make_upper(&mut fred);
        assert_eq!("F-RE.42D", fred);

        let mut empty = String::new();
        make_lower(&mut empty);
        assert_eq!("", empty);
        make_upper(&mut empty);
        assert_eq!("", empty);

        // Not in PDFium: characters outside ASCII change too, by their
        // simple mapping, and only up to a NUL.
        let mut wide = String::from("\u{c9}\u{df}\u{416}\0\u{c9}");
        make_lower(&mut wide);
        assert_eq!("\u{e9}\u{df}\u{436}\0\u{c9}", wide);
        make_upper(&mut wide);
        assert_eq!("\u{c9}\u{df}\u{416}\0\u{c9}", wide);
    }

    #[test]
    fn wide_string_trim() {
        let mut fred = String::from("  FRED  ");
        trim_whitespace(&mut fred);
        assert_eq!("FRED", fred);
        trim(&mut fred, &['E']);
        assert_eq!("FRED", fred);
        trim(&mut fred, &['F']);
        assert_eq!("RED", fred);
        trim(&mut fred, &['E', 'R', 'P']);
        assert_eq!("D", fred);

        let mut blank = String::from("   ");
        trim(&mut blank, &['E', 'R', 'P']);
        assert_eq!("   ", blank);
        trim(&mut blank, &['E']);
        assert_eq!("   ", blank);
        trim_whitespace(&mut blank);
        assert_eq!("", blank);

        let mut empty = String::new();
        trim(&mut empty, &['E', 'R', 'P']);
        assert_eq!("", empty);
        trim(&mut empty, &['E']);
        assert_eq!("", empty);
        trim_whitespace(&mut empty);
        assert_eq!("", empty);

        let mut abc = String::from("  ABCCBA  ");
        trim(&mut abc, &['A']);
        assert_eq!("  ABCCBA  ", abc);
        trim(&mut abc, &[' ', 'A']);
        assert_eq!("BCCB", abc);

        // Not in PDFium: the whole canonical set, and nothing else. U+00A0
        // and U+3000 are white space to `str::trim`, not to PDFium.
        let mut all = String::from("\t\n\x0b\x0c\r \u{a0}x\u{3000} \r\x0c\x0b\n\t");
        trim_whitespace(&mut all);
        assert_eq!("\u{a0}x\u{3000}", all);
    }

    #[test]
    fn wide_string_trim_front() {
        let mut fred = String::from("  FRED  ");
        trim_whitespace_front(&mut fred);
        assert_eq!("FRED  ", fred);
        trim_front(&mut fred, &['E']);
        assert_eq!("FRED  ", fred);
        trim_front(&mut fred, &['F']);
        assert_eq!("RED  ", fred);
        trim_front(&mut fred, &['E', 'R', 'P']);
        assert_eq!("D  ", fred);

        let mut blank = String::from("   ");
        trim_front(&mut blank, &['E', 'R', 'P']);
        assert_eq!("   ", blank);
        trim_front(&mut blank, &['E']);
        assert_eq!("   ", blank);
        trim_whitespace_front(&mut blank);
        assert_eq!("", blank);

        let mut empty = String::new();
        trim_front(&mut empty, &['E', 'R', 'P']);
        assert_eq!("", empty);
        trim_front(&mut empty, &['E']);
        assert_eq!("", empty);
        trim_whitespace_front(&mut empty);
        assert_eq!("", empty);
    }

    #[test]
    fn wide_string_trim_back() {
        let mut fred = String::from("  FRED  ");
        trim_whitespace_back(&mut fred);
        assert_eq!("  FRED", fred);
        trim_back(&mut fred, &['E']);
        assert_eq!("  FRED", fred);
        trim_back(&mut fred, &['D']);
        assert_eq!("  FRE", fred);
        trim_back(&mut fred, &['E', 'R', 'P']);
        assert_eq!("  F", fred);

        let mut blank = String::from("   ");
        trim_back(&mut blank, &['E', 'R', 'P']);
        assert_eq!("   ", blank);
        trim_back(&mut blank, &['E']);
        assert_eq!("   ", blank);
        trim_whitespace_back(&mut blank);
        assert_eq!("", blank);

        let mut empty = String::new();
        trim_back(&mut empty, &['E', 'R', 'P']);
        assert_eq!("", empty);
        trim_back(&mut empty, &['E']);
        assert_eq!("", empty);
        trim_whitespace_back(&mut empty);
        assert_eq!("", empty);
    }

    #[test]
    fn wide_string_from_utf8() {
        assert_eq!("", from_utf8(b""));
        assert_eq!(
            "x\u{80}\u{ff}\u{d7ff}\u{e000}\u{ff2c}\u{ffff}y",
            from_utf8("x\u{80}\u{ff}\u{d7ff}\u{e000}\u{ff2c}\u{ffff}y".as_bytes())
        );
    }

    #[test]
    fn wide_string_from_utf8_supplementary() {
        assert_eq!(
            "\u{10000}\u{1f3a8}\u{10ffff}",
            from_utf8("\u{10000}🎨\u{10ffff}".as_bytes())
        );
    }

    #[test]
    fn wide_string_from_utf8_error_recovery() {
        // Invalid continuation
        assert_eq!("(A)", from_utf8(b"(\xc2\x41)"));
        assert_eq!("()", from_utf8(b"(\xc2\xc2)"));
        assert_eq!("()", from_utf8(b"(\xc2\xff\x80)"));
        // Invalid leading
        assert_eq!("()", from_utf8(b"(\x80\x80)"));
        assert_eq!("()", from_utf8(b"(\xff\x80\x80)"));
        assert_eq!("()", from_utf8(b"(\xf8\x80\x80\x80\x80)"));
        assert_eq!("()", from_utf8(b"(\xf8\x88\x80\x80\x80)"));
        // Code point greater than U+10FFFF
        assert_eq!("()", from_utf8(b"(\xf4\x90\x80\x80)"));

        // Not in PDFium: a sequence cut short at the end, an overlong form,
        // and a continuation byte too many.
        assert_eq!("(", from_utf8(b"(\xe2\x82"));
        assert_eq!("(\0)", from_utf8(b"(\xc0\x80)"));
        assert_eq!("(/)", from_utf8(b"(\xe0\x80\xaf)"));
        assert_eq!("(\u{e9})", from_utf8(b"(\xc3\xa9\xa9)"));
    }

    #[test]
    fn wide_string_utf8_encode_decode_consistency() {
        let wstr: String = (0..0x10000).filter_map(char::from_u32).collect();
        assert_eq!(0xf800, get_length(&wstr));

        let bstr = fx_utf8_encode(&wstr);
        let wstr2 = from_utf8(&bstr);
        assert_eq!(wstr, wstr2);
    }

    // `UTF8EncodeDecodeConsistencyUnpairedHighSurrogates` and
    // `UTF8EncodeDecodeConsistencyUnpairedLowSurrogates` cannot be ported: a
    // `String` has no unpaired surrogates to encode. What decoding does with
    // them is tested here instead.
    #[test]
    fn wide_string_from_utf8_surrogates() {
        // High, low, and a pair, each surrogate encoded on its own.
        assert_eq!("(\u{fffd})", from_utf8(b"(\xed\xa0\x80)"));
        assert_eq!("(\u{fffd})", from_utf8(b"(\xed\xb0\x80)"));
        assert_eq!(
            "(\u{fffd}\u{fffd})",
            from_utf8(b"(\xed\xa0\xbc\xed\xbe\xa8)")
        );
    }

    #[test]
    fn wide_string_from_utf16be() {
        let utf16be_decode_cases: &[(&[u8], &str)] = &[
            (b"", ""),
            (b"\0a\0b\0c", "abc"),
            (b"\0a\0b\0c\0\0\0d\0e\0f", "abc\0def"),
            (b" &", "…"),
            (b"\xD8\x3C\xDF\xA8", "🎨"),
        ];
        for (i, &(input, out)) in utf16be_decode_cases.iter().enumerate() {
            assert_eq!(from_utf16be(input), out, " for case number {i}");
        }

        // Not in PDFium: an odd byte at the end, and surrogates without a
        // partner, which PDFium keeps.
        assert_eq!("a", from_utf16be(b"\0a\0"));
        assert_eq!("", from_utf16be(b"a"));
        assert_eq!("(\u{fffd})", from_utf16be(b"\0(\xD8\x3C\0)"));
        assert_eq!("(\u{fffd})", from_utf16be(b"\0(\xDF\xA8\0)"));
        assert_eq!("\u{fffd}\u{fffd}", from_utf16be(b"\xDF\xA8\xD8\x3C"));
        assert_eq!("\u{fffd}🎨", from_utf16be(b"\xD8\x3C\xD8\x3C\xDF\xA8"));
    }

    #[test]
    fn wide_string_from_utf16le() {
        let utf16le_decode_cases: &[(&[u8], &str)] = &[
            (b"", ""),
            (b"a\0b\0c\0", "abc"),
            (b"a\0b\0c\0\0\0d\0e\0f\0", "abc\0def"),
            (b"& ", "…"),
            (b"\x3C\xD8\xA8\xDF", "🎨"),
        ];
        for (i, &(input, out)) in utf16le_decode_cases.iter().enumerate() {
            assert_eq!(from_utf16le(input), out, " for case number {i}");
        }

        // Not in PDFium.
        assert_eq!("a", from_utf16le(b"a\0b"));
        assert_eq!("(\u{fffd})", from_utf16le(b"(\0\x3C\xD8)\0"));
    }

    #[test]
    fn wide_string_to_utf16le() {
        // The case `L"abc\0def"` of the original shows that a `WideString`
        // made from a C string ends at the NUL; here the NUL is kept.
        let utf16le_encode_cases: &[(&str, &[u8])] = &[
            ("", b"\0\0"),
            ("abc", b"a\0b\0c\0\0\0"),
            ("abcdef", b"a\0b\0c\0d\0e\0f\0\0\0"),
            ("abc\0def", b"a\0b\0c\0\0\0d\0e\0f\0\0\0"),
            ("\u{aabb}\u{ccdd}", b"\xbb\xaa\xdd\xcc\0\0"),
            ("\u{3132}\u{6162}", b"\x32\x31\x62\x61\0\0"),
            ("🎨", b"\x3C\xD8\xA8\xDF\0\0"),
        ];
        for (i, &(ws, bs)) in utf16le_encode_cases.iter().enumerate() {
            assert_eq!(bs, to_utf16le(ws).as_bytes(), " for case number {i}");
        }
    }

    #[test]
    fn wide_string_to_ucs2le() {
        let ucs2le_encode_cases: &[(&str, &[u8])] = &[
            ("", b"\0\0"),
            ("abc", b"a\0b\0c\0\0\0"),
            ("abcdef", b"a\0b\0c\0d\0e\0f\0\0\0"),
            ("abc\0def", b"a\0b\0c\0\0\0d\0e\0f\0\0\0"),
            ("\u{aabb}\u{ccdd}", b"\xbb\xaa\xdd\xcc\0\0"),
            ("\u{3132}\u{6162}", b"\x32\x31\x62\x61\0\0"),
            ("🎨", b"\0\0"),
        ];
        for (i, &(ws, bs)) in ucs2le_encode_cases.iter().enumerate() {
            assert_eq!(bs, to_ucs2le(ws).as_bytes(), " for case number {i}");
        }
    }

    #[test]
    fn wide_string_encode_entities() {
        assert_eq!(
            encode_entities("Symbols &<>'\"."),
            "Symbols &amp;&lt;&gt;&apos;&quot;."
        );
    }

    #[test]
    fn wide_string_is_ascii() {
        assert!("xy\u{7f}z".is_ascii());
        assert!(!"xy\u{80}z".is_ascii());
        assert!(!"xy\u{2041}z".is_ascii());
    }

    #[test]
    fn wide_string_equals_ascii() {
        assert!(equals_ascii("", b""));
        assert!(!equals_ascii("A", b""));
        assert!(!equals_ascii("", b"A"));
        assert!(!equals_ascii("A", b"B"));
        assert!(equals_ascii("ABC", b"ABC"));
        assert!(!equals_ascii("ABC", b"AEC"));
        assert!(!equals_ascii("\u{c1}", b"\x41"));
        assert!(!equals_ascii("\u{141}", b"\x41"));
        // Not in PDFium: the UTF-8 bytes of a character are not it.
        assert!(!equals_ascii("\u{c1}", b"\xc3\x81"));
    }

    #[test]
    fn wide_string_equals_ascii_no_case() {
        assert!(equals_ascii_no_case("", b""));
        assert!(!equals_ascii_no_case("A", b"b"));
        assert!(equals_ascii_no_case("AbC", b"aBc"));
        assert!(!equals_ascii_no_case("ABc", b"AeC"));
        assert!(!equals_ascii_no_case("\u{c1}", b"\x41"));
        assert!(!equals_ascii_no_case("\u{141}", b"\x41"));
    }

    #[test]
    fn wide_string_to_ascii() {
        assert_eq!(
            b"x\x02\x7f\x22\x0cy",
            to_ascii("x\u{82}\u{ff}\u{122}\u{208c}y").as_bytes()
        );
    }

    #[test]
    fn wide_string_to_latin1() {
        assert_eq!(
            b"x\x82\xff\x22\x8cy",
            to_latin1("x\u{82}\u{ff}\u{122}\u{208c}y").as_bytes()
        );
    }

    #[test]
    fn wide_string_to_def_ansi() {
        assert_eq!("", to_def_ansi(""));
        assert_eq!(
            b"x\x80\xffy",
            to_def_ansi("x\u{80}\u{ff}\u{100}\u{208c}y").as_bytes()
        );
    }

    #[test]
    fn wide_string_from_ascii() {
        assert_eq!("", from_ascii(b""));
        assert_eq!("x\u{2}\u{7f}y", from_ascii(b"x\x82\xffy"));
    }

    #[test]
    fn wide_string_from_latin1() {
        assert_eq!("", from_latin1(b""));
        assert_eq!("x\u{82}\u{ff}y", from_latin1(b"x\x82\xffy"));
    }

    #[test]
    fn wide_string_from_def_ansi() {
        assert_eq!("", from_def_ansi(b""));
        assert_eq!("x\u{80}\u{ff}y", from_def_ansi(b"x\x80\xffy"));
    }

    #[test]
    fn wide_string_view_trimmed_right() {
        let fred = "FRED";
        assert_eq!("FRED", trimmed_right(fred, 'E'));
        assert_eq!("FRE", trimmed_right(fred, 'D'));
        let fredd = "FREDD";
        assert_eq!("FRE", trimmed_right(fredd, 'D'));
    }

    #[test]
    fn wide_string_format_integer() {
        // Base case of 0.
        assert_eq!("0", format_integer(0));

        // Positive ordinary number.
        assert_eq!("123456", format_integer(123456));

        // Negative ordinary number.
        assert_eq!("-123456", format_integer(-123456));

        // int limits.
        assert_eq!("2147483647", format_integer(i32::MAX));
        assert_eq!("-2147483648", format_integer(i32::MIN));
    }

    #[test]
    fn wide_string_fx_hash_code_wide() {
        assert_eq!(0, fx_hash_code_get_w(""));
        assert_eq!(65, fx_hash_code_get_w("A"));
        assert_eq!(97, fx_hash_code_get_lowered_w("A"));
        assert_eq!(1313 * 65 + 66, fx_hash_code_get_w("AB"));
        assert_eq!(
            fx_hash_code_get_as_if_w(b"AB\xff"),
            fx_hash_code_get_w("AB\u{ff}")
        );
        assert_eq!(
            fx_hash_code_get_lowered_as_if_w(b"AB\xff"),
            fx_hash_code_get_lowered_w("AB\u{ff}")
        );
    }

    // Not in PDFium.
    #[test]
    fn wide_string_compare_no_case_and_get_integer() {
        assert_eq!(0, compare_no_case("", ""));
        assert_eq!(0, compare_no_case("Fred", "fRED"));
        assert_eq!(0, compare_no_case("\u{e9}t\u{e9}", "\u{c9}T\u{c9}"));
        assert!(compare_no_case("abc", "ABD") < 0);
        assert!(compare_no_case("abd", "ABC") > 0);
        assert!(compare_no_case("", "a") < 0);
        assert!(compare_no_case("a", "") > 0);
        assert!(compare_no_case("ab", "a") > 0);

        assert_eq!(0, get_integer(""));
        assert_eq!(42, get_integer("42"));
        assert_eq!(-42, get_integer("  -42abc"));
        assert_eq!(0, get_integer("abc"));
        assert_eq!(i32::MAX, get_integer("99999999999"));

        assert_eq!("a\u{e9}", to_utf8("a\u{e9}"));
        assert_eq!(b"a\xc3\xa9", to_utf8("a\u{e9}").as_bytes());
    }
}
