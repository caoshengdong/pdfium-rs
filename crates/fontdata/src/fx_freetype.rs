// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxge/freetype/fx_freetype.cpp, fx_freetype.h
// (kVariantBit, SearchNode, FXFT_unicode_from_adobe_name,
// FXFT_adobe_name_from_unicode; the rest of the file drives FreeType)

//! Glyph names and Unicode: from a name to its code point and back.

use crate::pstables::{at, ft_get_adobe_glyph_index, pair_at};

/// `kVariantBit`: set in the result of [`fxft_unicode_from_adobe_name`]
/// for a name with a suffix after a dot, such as `A.swash`.
pub const VARIANT_BIT: u32 = 0x8000_0000;

/// The digit of an upper case hexadecimal character, 16 for any other.
///
/// The C code subtracts in `unsigned int`, so that a character below `'0'`
/// or `'A'` becomes a huge number; the wrapping subtraction does the same.
fn upper_hex_digit(c: u8) -> u32 {
    let mut d = (c as u32).wrapping_sub(b'0' as u32);
    if d >= 10 {
        d = (c as u32).wrapping_sub(b'A' as u32);
        if d >= 6 {
            d = 16;
        } else {
            d += 10;
        }
    }
    d
}

/// `FXFT_unicode_from_adobe_name`: the Unicode value a glyph name stands
/// for, zero if it stands for none.
///
/// - `uniXXXX`, with exactly four upper case hexadecimal digits, is that
///   code point.
/// - `uXXXX` to `uXXXXXX`, with four to six such digits, likewise.
/// - Any other name is looked up in the Adobe Glyph List, up to its first
///   dot that is not its first character.
///
/// If the name goes on with a dot and a suffix (`uni0041.swash`,
/// `A.swash`), [`VARIANT_BIT`] is set in the result. The C function returns
/// the same bits as an `int`; `CFX_Face::UnicodeFromAdobeName` masks the
/// bit off.
///
/// The name ends at its first zero byte, if it has one, as the C string
/// would.
pub fn fxft_unicode_from_adobe_name(glyph_name: impl AsRef<[u8]>) -> u32 {
    let glyph_name = glyph_name.as_ref();
    let end = glyph_name
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(glyph_name.len());
    let glyph_name = &glyph_name[..end];
    // The character at `i`, the terminating zero from the end on.
    let ch = |i: usize| glyph_name.get(i).copied().unwrap_or(0);

    // If the name begins with `uni', then the glyph name may be a
    // hard-coded unicode character code.
    if ch(0) == b'u' && ch(1) == b'n' && ch(2) == b'i' {
        // determine whether the next four characters following are
        // hexadecimal.
        let mut count = 4;
        let mut value: u32 = 0;
        let mut p = 3;
        while count > 0 {
            // Exit if a non-uppercase hexadecimal character was found.
            let d = upper_hex_digit(ch(p));
            if d >= 16 {
                break;
            }
            value = (value << 4) + d;
            count -= 1;
            p += 1;
        }

        // there must be exactly four hex digits
        if count == 0 {
            if ch(p) == 0 {
                return value;
            }
            if ch(p) == b'.' {
                return value | VARIANT_BIT;
            }
        }
    }

    // If the name begins with `u', followed by four to six uppercase
    // hexadecimal digits, it is a hard-coded unicode character code.
    if ch(0) == b'u' {
        let mut count = 6;
        let mut value: u32 = 0;
        let mut p = 1;
        while count > 0 {
            let d = upper_hex_digit(ch(p));
            if d >= 16 {
                break;
            }
            value = (value << 4) + d;
            count -= 1;
            p += 1;
        }

        if count <= 2 {
            if ch(p) == 0 {
                return value;
            }
            if ch(p) == b'.' {
                return value | VARIANT_BIT;
            }
        }
    }

    // Look for a non-initial dot in the glyph name in order to
    // find variants like `A.swash', `e.final', etc.
    let dot = glyph_name
        .iter()
        .skip(1)
        .position(|&b| b == b'.')
        .map(|i| i + 1);

    // now look up the glyph in the Adobe Glyph List
    match dot {
        None => ft_get_adobe_glyph_index(glyph_name),
        Some(dot) => ft_get_adobe_glyph_index(&glyph_name[..dot]) | VARIANT_BIT,
    }
}

/// `SearchNode`: looks for `unicode` in the node of the glyph list at
/// `table_offset` and below it. The letters of the node are put after the
/// first `name_offset` characters of `name_buf`; if the value is found,
/// `name_buf` is its name.
fn search_node(
    name_buf: &mut Vec<u8>,
    name_offset: usize,
    table_offset: usize,
    unicode: u16,
) -> bool {
    let mut table_offset = table_offset;

    // copy letters
    name_buf.truncate(name_offset);
    loop {
        let letter = at(table_offset);
        name_buf.push(letter & 0x7f);
        table_offset += 1;
        if letter & 0x80 == 0 {
            break;
        }
    }
    let name_offset = name_buf.len();

    // get child count
    let count = (at(table_offset) & 0x7f) as usize;

    // check if we have value for this node
    if at(table_offset) & 0x80 != 0 {
        let thiscode = pair_at(table_offset + 1) as u16;
        if thiscode == unicode {
            // found it!
            return true;
        }
        table_offset += 3;
    } else {
        table_offset += 1;
    }

    // now search in sub-nodes
    for i in 0..count {
        let child_offset = pair_at(table_offset + i * 2);
        if search_node(name_buf, name_offset, child_offset, unicode) {
            // found in child
            return true;
        }
    }

    false
}

/// `FXFT_adobe_name_from_unicode`: the first name of the Adobe Glyph List,
/// in the order of the compressed list, whose value is `unicode`; empty if
/// there is none.
///
/// Only the low 16 bits of `unicode` are compared, as in C++, where the
/// `wchar_t` is cast to `unsigned short`: `0x10041` gives `A`.
///
/// The whole list is searched for every call, as in PDFium.
pub fn fxft_adobe_name_from_unicode(unicode: u32) -> String {
    let unicode = unicode as u16;
    let mut name_buf = Vec::new();

    // start from top level node
    let count = at(1) as usize;
    for i in 0..count {
        let child_offset = pair_at(i * 2 + 2);
        if search_node(&mut name_buf, 0, child_offset, unicode) {
            // The letters have bit 7 taken off: they are ASCII.
            return name_buf.into_iter().map(char::from).collect();
        }
    }

    // failed, clear the buffer
    String::new()
}
