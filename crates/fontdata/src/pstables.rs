// pstables.h
//
//   PostScript glyph names.
//
// Copyright (C) 2005-2026 by
// David Turner, Robert Wilhelm, and Werner Lemberg.
//
// This file is part of the FreeType project, and may only be used,
// modified, and distributed under the terms of the FreeType project
// license, LICENSE.TXT.  By continuing to use, modify, or distribute
// this file you indicate that you have read the license and
// understand and accept it fully.
//
// Ported from PDFium: third_party/freetype/include/pstables.h
// (ft_adobe_glyph_list, ft_get_adobe_glyph_index)

//! FreeType's compressed Adobe Glyph List and the search through it.
//!
//! The list is a trie of the glyph names. A node is, in this order:
//!
//! - the letters that lead to it, each but the last with bit 7 set;
//! - a byte whose bits 0 to 6 are the number of children, and whose bit 7
//!   says that the name that ends here has a value;
//! - that value, a Unicode code point in two bytes, big-endian, if any;
//! - the offsets of the children from the start of the list, two bytes
//!   each, big-endian, in the order of their first letters.
//!
//! The root, at offset 0, has no letters: a zero byte, the number of
//! children, their offsets.

/// `ft_adobe_glyph_list`: the compressed Adobe Glyph List, as FreeType's
/// `glnames.py` generated it. `tools/gen_fontdata.py` copies it out of
/// `pstables.h`.
pub static FT_ADOBE_GLYPH_LIST: [u8; 55997] = *include_bytes!("../data/ft_adobe_glyph_list.bin");

/// The byte of the list at `offset`, zero outside it. The list never sends
/// a reader outside itself; this only keeps the reads free of panics.
#[inline]
pub(crate) fn at(offset: usize) -> u8 {
    FT_ADOBE_GLYPH_LIST.get(offset).copied().unwrap_or(0)
}

/// The two bytes at `offset` as a big-endian number.
#[inline]
pub(crate) fn pair_at(offset: usize) -> usize {
    ((at(offset) as usize) << 8) | at(offset.saturating_add(1)) as usize
}

/// `ft_get_adobe_glyph_index`: the Unicode value of a glyph name of the
/// Adobe Glyph List, zero if the name is not in it.
///
/// `name` is what C passes as `name` and `limit`. A byte above `0x7F`
/// matches no letter of the list, whether C's `char` is signed or not.
pub fn ft_get_adobe_glyph_index(name: &[u8]) -> u32 {
    let mut name = name.iter().copied();
    let Some(mut c) = name.next() else {
        return 0;
    };

    // The children of the root, searched by their first letter.
    let count = at(1) as usize;
    let children = 2usize;
    let mut min = 0usize;
    let mut max = count;
    let mut p = loop {
        if min >= max {
            return 0;
        }
        let mid = (min + max) >> 1;
        let q = pair_at(children + mid * 2);
        let c2 = at(q) & 127;
        if c2 == c {
            break q;
        }
        if c2 < c {
            min = mid + 1;
        } else {
            max = mid;
        }
    };

    loop {
        // Here `at(p) & 127 == c`.
        let Some(next) = name.next() else {
            if at(p) & 128 == 0 && at(p + 1) & 128 != 0 {
                return pair_at(p + 2) as u32;
            }
            return 0;
        };
        c = next;
        if at(p) & 128 != 0 {
            // More letters on the way to this node.
            p += 1;
            if c != at(p) & 127 {
                return 0;
            }
            continue;
        }

        p += 1;
        let count = at(p) & 127;
        if at(p) & 128 != 0 {
            p += 2;
        }
        p += 1;

        let mut found = None;
        for _ in 0..count {
            let q = pair_at(p);
            if c == at(q) & 127 {
                found = Some(q);
                break;
            }
            p += 2;
        }
        match found {
            Some(q) => p = q,
            None => return 0,
        }
    }
}
