// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/fpdf_parser_utility.cpp,
// fpdf_parser_utility.h

//! Character classes, names, and small checks on dictionaries.
//!
//! Left out: `operator<<(std::ostream&, const CPDF_Object*)`, which writes an
//! object for the content stream generator.

use std::rc::Rc;

use fxcrt::ByteString;
use fxcrt::extension::{fxsys_hex_char_to_int, fxsys_int_to_two_hex_chars};
use fxcrt::stream::{FileSize, SeekableReadStream};

use crate::array::Array;
use crate::dictionary::Dictionary;
use crate::object::to_dictionary;

const W: u8 = b'W';
const N: u8 = b'N';
const D: u8 = b'D';
const R: u8 = b'R';

/// `kPDFCharTypes`: indexed by 8-bit character code, contains either:
///   'W' - for whitespace: NUL, TAB, CR, LF, FF, SPACE, 0x80, 0xff
///   'N' - for numeric: 0123456789+-.
///   'D' - for delimiter: %()/<>[]{}
///   'R' - otherwise.
///
/// Use the accessors below instead of this table.
#[rustfmt::skip]
pub const PDF_CHAR_TYPES: [u8; 256] = [
    // NUL  SOH  STX  ETX  EOT  ENQ  ACK  BEL  BS   HT   LF   VT   FF   CR   SO
    // SI
    W, R, R, R, R, R, R, R, R, W, W, R, W, W, R,
    R,
    // DLE  DC1  DC2  DC3  DC4  NAK  SYN  ETB  CAN  EM   SUB  ESC  FS   GS   RS
    // US
    R, R, R, R, R, R, R, R, R, R, R, R, R, R, R,
    R,
    // SP    !    "    #    $    %    &    '    (    )    *    +    ,    -    .
    // /
    W, R, R, R, R, D, R, R, D, D, R, N, R, N, N,
    D,
    // 0    1    2    3    4    5    6    7    8    9    :    ;    <    =    > ?
    N, N, N, N, N, N, N, N, N, N, R, R, D, R, D,
    R,
    // @    A    B    C    D    E    F    G    H    I    J    K    L    M    N O
    R, R, R, R, R, R, R, R, R, R, R, R, R, R, R,
    R,
    // P    Q    R    S    T    U    V    W    X    Y    Z    [    \    ]    ^ _
    R, R, R, R, R, R, R, R, R, R, R, D, R, D, R,
    R,
    // `    a    b    c    d    e    f    g    h    i    j    k    l    m    n o
    R, R, R, R, R, R, R, R, R, R, R, R, R, R, R,
    R,
    // p    q    r    s    t    u    v    w    x    y    z    {    |    }    ~
    // DEL
    R, R, R, R, R, R, R, R, R, R, R, D, R, D, R,
    R,
    W, R, R, R, R, R, R, R, R, R, R, R, R, R, R,
    R, R, R, R, R, R, R, R, R, R, R, R, R, R, R,
    R, R, R, R, R, R, R, R, R, R, R, R, R, R, R,
    R, R, R, R, R, R, R, R, R, R, R, R, R, R, R,
    R, R, R, R, R, R, R, R, R, R, R, R, R, R, R,
    R, R, R, R, R, R, R, R, R, R, R, R, R, R, R,
    R, R, R, R, R, R, R, R, R, R, R, R, R, R, R,
    R, R, R, R, R, R, R, R, R, R, R, R, R, R, R,
    R, R, R, R, R, R, R, W,
];

/// `GetPDFCharTypeFromArray`
#[inline]
pub const fn get_pdf_char_type_from_array(c: u8) -> u8 {
    PDF_CHAR_TYPES[c as usize]
}

/// `PDFCharIsWhitespace`
#[inline]
pub const fn pdf_char_is_whitespace(c: u8) -> bool {
    get_pdf_char_type_from_array(c) == W
}

/// `PDFCharIsNumeric`
#[inline]
pub const fn pdf_char_is_numeric(c: u8) -> bool {
    get_pdf_char_type_from_array(c) == N
}

/// `PDFCharIsDelimiter`
#[inline]
pub const fn pdf_char_is_delimiter(c: u8) -> bool {
    get_pdf_char_type_from_array(c) == D
}

/// `PDFCharIsOther`
#[inline]
pub const fn pdf_char_is_other(c: u8) -> bool {
    get_pdf_char_type_from_array(c) == R
}

/// `PDFCharIsLineEnding`
#[inline]
pub const fn pdf_char_is_line_ending(c: u8) -> bool {
    c == b'\r' || c == b'\n'
}

/// `GetHeaderOffset`: the offset of the PDF header, which may come after as
/// much as 1024 bytes of other things. `None` if the header cannot be found
/// or the file cannot be read.
pub fn get_header_offset(file: &dyn SeekableReadStream) -> Option<FileSize> {
    const BUF_SIZE: usize = 4;

    let mut buf = [0u8; BUF_SIZE];
    for offset in 0..=1024 {
        if !file.read_block_at_offset(&mut buf, offset) {
            return None;
        }
        if &buf == b"%PDF" {
            return Some(offset);
        }
    }
    None
}

/// `PDF_NameDecode`: undoes the `#xx` escapes of a name. A `#` that is not
/// followed by two more bytes is kept, and a byte after it that is not a hex
/// digit counts as 0.
pub fn pdf_name_decode(orig: &[u8]) -> ByteString {
    let src_size = orig.len();
    let mut dest = Vec::with_capacity(src_size);
    let mut i = 0;
    while i < src_size {
        if orig[i] == b'#' && i + 2 < src_size {
            // Truncation intended: the C++ stores the sum in a `char`.
            dest.push(
                (fxsys_hex_char_to_int(orig[i + 1]) * 16 + fxsys_hex_char_to_int(orig[i + 2]))
                    as u8,
            );
            i += 2;
        } else {
            dest.push(orig[i]);
        }
        i += 1;
    }
    ByteString::from(dest)
}

/// `PDF_NameEncode`: escapes what cannot be written in a name as it is.
pub fn pdf_name_encode(orig: &ByteString) -> ByteString {
    let needs_escape = |ch: u8| {
        ch >= 0x80 || pdf_char_is_whitespace(ch) || ch == b'#' || pdf_char_is_delimiter(ch)
    };

    let src = orig.as_bytes();
    if !src.iter().any(|&ch| needs_escape(ch)) {
        return orig.clone();
    }

    let mut dest = Vec::with_capacity(src.len() + 8);
    for &ch in src {
        if needs_escape(ch) {
            dest.push(b'#');
            dest.extend_from_slice(&fxsys_int_to_two_hex_chars(ch));
            continue;
        }
        dest.push(ch);
    }
    ByteString::from(dest)
}

/// `ReadArrayElementsToVector`: `count` elements of `array` as floats. An
/// element the array does not have is 0.
pub fn read_array_elements_to_vector(array: &Array, count: usize) -> Vec<f32> {
    (0..count).map(|i| array.get_float_at(i)).collect()
}

/// `ValidateDictType`: whether `dict` is there and has a /Type name entry
/// that matches `type_name`.
pub fn validate_dict_type(dict: Option<&Dictionary>, type_name: &[u8]) -> bool {
    debug_assert!(!type_name.is_empty());
    dict.is_some_and(|dict| dict.get_name_for("Type") == type_name)
}

/// `ValidateDictAllResourcesOfType`: whether `dict` is there and all its
/// entries are dictionaries of `type_name`.
pub fn validate_dict_all_resources_of_type(dict: Option<&Dictionary>, type_name: &[u8]) -> bool {
    let Some(dict) = dict else {
        return false;
    };
    for (_, value) in dict.entries() {
        let entry: Option<Rc<Dictionary>> = to_dictionary(value.get_direct());
        if !validate_dict_type(entry.as_deref(), type_name) {
            return false;
        }
    }
    true
}

/// `ValidateFontResourceDict`: shorthand for
/// `validate_dict_all_resources_of_type(dict, "Font")`.
pub fn validate_font_resource_dict(dict: Option<&Dictionary>) -> bool {
    validate_dict_all_resources_of_type(dict, b"Font")
}

/// `ValidateDictOptionalType`: like [`validate_dict_type`], but /Type can
/// also not exist.
pub fn validate_dict_optional_type(dict: Option<&Dictionary>, type_name: &[u8]) -> bool {
    debug_assert!(!type_name.is_empty());
    dict.is_some_and(|dict| !dict.key_exist("Type") || dict.get_name_for("Type") == type_name)
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/parser/fpdf_parser_utility_unittest.cpp

    use super::*;
    use crate::object::Name;
    use crate::reference::Reference;
    use crate::{IndirectObjectHolder, PdfString};

    #[test]
    fn parser_utility_test_name_decode() {
        assert_eq!(pdf_name_decode(b""), "");
        assert_eq!(pdf_name_decode(b"A"), "A");
        assert_eq!(pdf_name_decode(b"#"), "#");
        assert_eq!(pdf_name_decode(b"#4"), "#4");
        assert_eq!(pdf_name_decode(b"#41"), "A");
        assert_eq!(pdf_name_decode(b"#411"), "A1");
    }

    #[test]
    fn parser_utility_test_name_encode() {
        assert_eq!(pdf_name_encode(&"".into()), "");
        assert_eq!(pdf_name_encode(&"A".into()), "A");
        assert_eq!(pdf_name_encode(&"#".into()), "#23");
        assert_eq!(pdf_name_encode(&" ".into()), "#20");
        assert_eq!(
            pdf_name_encode(&"!@#$%^&*()<>[]".into()),
            "!@#23$#25^&*#28#29#3C#3E#5B#5D"
        );
        assert_eq!(pdf_name_encode(&ByteString::from(&b"\xc2"[..])), "#C2");
        assert_eq!(
            pdf_name_encode(&ByteString::from(&b"f\xc2\xa5"[..])),
            "f#C2#A5"
        );
    }

    #[test]
    fn parser_utility_test_validate_dict_type() {
        let dict = Dictionary::new();

        // No type.
        assert!(!validate_dict_type(Some(&dict), b"foo"));
        assert!(!validate_dict_type(Some(&dict), b"bar"));

        // Add the wrong object type.
        dict.set_for("Type", PdfString::from_wide("foo"));
        assert!(!validate_dict_type(Some(&dict), b"foo"));
        assert!(!validate_dict_type(Some(&dict), b"bar"));

        // Add the correct object type.
        dict.set_for("Type", Name::new("foo"));
        assert!(validate_dict_type(Some(&dict), b"foo"));
        assert!(!validate_dict_type(Some(&dict), b"bar"));
    }

    #[test]
    fn parser_utility_test_with_fixture_validate_dict_all_resources_of_type() {
        {
            // Direct dictionary.
            let dict = Dictionary::new();

            // Empty dict is ok.
            assert!(validate_dict_all_resources_of_type(Some(&dict), b"foo"));
            assert!(validate_dict_all_resources_of_type(Some(&dict), b"bar"));

            // nullptr is not.
            assert!(!validate_dict_all_resources_of_type(None, b"foo"));
            assert!(!validate_dict_all_resources_of_type(None, b"bar"));

            // Add two correct dictionary entries and one string entry.
            let new_dict = Dictionary::new();
            dict.set_for("f1", new_dict.clone());
            new_dict.set_for("Type", Name::new("foo"));
            let new_dict = Dictionary::new();
            dict.set_for("f2", new_dict.clone());
            new_dict.set_for("Type", Name::new("foo"));
            dict.set_for("f3", PdfString::from_wide("foo"));
            assert!(!validate_dict_all_resources_of_type(Some(&dict), b"foo"));
            assert!(!validate_dict_all_resources_of_type(Some(&dict), b"bar"));

            // Change the string entry to a dictionary, but with the wrong
            // /Type.
            let new_dict = Dictionary::new();
            dict.set_for("f3", new_dict.clone());
            new_dict.set_for("Type", Name::new("bar"));
            assert!(!validate_dict_all_resources_of_type(Some(&dict), b"foo"));
            assert!(!validate_dict_all_resources_of_type(Some(&dict), b"bar"));

            // Change the /Type to match.
            new_dict.set_for("Type", Name::new("foo"));
            assert!(validate_dict_all_resources_of_type(Some(&dict), b"foo"));
            assert!(!validate_dict_all_resources_of_type(Some(&dict), b"bar"));
        }

        {
            // Indirect dictionary.
            let doc = IndirectObjectHolder::new();
            let dict = Dictionary::new();

            // Add a correct dictionary entry.
            let new_dict = Dictionary::new();
            doc.add_indirect_object(new_dict.clone());
            new_dict.set_for("Type", Name::new("foo"));
            dict.set_for("f1", Reference::new(Some(&doc), new_dict.get_obj_num()));

            assert!(validate_dict_all_resources_of_type(Some(&dict), b"foo"));
            assert!(!validate_dict_all_resources_of_type(Some(&dict), b"bar"));
        }
    }

    #[test]
    fn parser_utility_test_validate_dict_optional_type() {
        let dict = Dictionary::new();

        // No type is ok.
        assert!(validate_dict_optional_type(Some(&dict), b"foo"));
        assert!(validate_dict_optional_type(Some(&dict), b"bar"));

        // Add the wrong object type.
        dict.set_for("Type", PdfString::from_wide("foo"));
        assert!(!validate_dict_optional_type(Some(&dict), b"foo"));
        assert!(!validate_dict_optional_type(Some(&dict), b"bar"));

        // Add the correct object type.
        dict.set_for("Type", Name::new("foo"));
        assert!(validate_dict_optional_type(Some(&dict), b"foo"));
        assert!(!validate_dict_optional_type(Some(&dict), b"bar"));
    }

    /// The table against the description in its comment.
    #[test]
    fn char_type_table_matches_its_description() {
        for c in 0..=255u8 {
            let expected = match c {
                0 | b'\t' | b'\r' | b'\n' | 0x0c | b' ' | 0x80 | 0xff => W,
                b'0'..=b'9' | b'+' | b'-' | b'.' => N,
                b'%' | b'(' | b')' | b'/' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' => D,
                _ => R,
            };
            assert_eq!(get_pdf_char_type_from_array(c), expected, "byte {c:#x}");
        }
    }
}
