// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The glyph name functions against the glyph list read in a plain way,
//! and the corners of their behaviour that PDFium's tests leave out.

mod common;

use std::collections::HashMap;

use common::glyph_list_entries;
use fontdata::{
    VARIANT_BIT, ft_get_adobe_glyph_index, fxft_adobe_name_from_unicode,
    fxft_unicode_from_adobe_name,
};

#[test]
fn every_name_of_the_list_is_found() {
    let entries = glyph_list_entries();
    assert_eq!(entries.len(), 4401);
    let mut seen = HashMap::new();
    for (name, value) in &entries {
        assert!(
            seen.insert(name.clone(), *value).is_none(),
            "name twice in the list"
        );
        assert_eq!(ft_get_adobe_glyph_index(name), *value as u32);
        // `CFX_Face::AdobeNameFromUnicode` has room for 63 characters.
        assert!(name.len() < 64);
        assert!(name.iter().all(|b| b.is_ascii_graphic()));
        // No name of the list is taken for a `uniXXXX` or `uXXXX` code.
        assert_eq!(fxft_unicode_from_adobe_name(name), *value as u32);
        let variant = [&name[..], b".sc"].concat();
        assert_eq!(
            fxft_unicode_from_adobe_name(variant),
            *value as u32 | VARIANT_BIT
        );
    }
    // A prefix of a name is found only if it is a name itself.
    for (name, _) in &entries {
        let prefix = &name[..name.len() - 1];
        let expected = seen.get(prefix).copied().unwrap_or(0) as u32;
        assert_eq!(ft_get_adobe_glyph_index(prefix), expected);
    }
}

#[test]
fn every_unicode_gets_its_first_name() {
    // The first name in the order of the list, for each value.
    let mut first: HashMap<u16, Vec<u8>> = HashMap::new();
    for (name, value) in glyph_list_entries() {
        first.entry(value).or_insert(name);
    }
    // Every value that has a name, and one in 97 of those that have none:
    // for each of these the whole list is searched, in the same way.
    for unicode in 0..=0xffffu16 {
        let expected = first.get(&unicode).map(|name| &name[..]).unwrap_or(b"");
        if expected.is_empty() && unicode % 97 != 0 {
            continue;
        }
        assert_eq!(
            fxft_adobe_name_from_unicode(unicode as u32).as_bytes(),
            expected
        );
    }
    // Only the low 16 bits are looked at.
    assert_eq!(fxft_adobe_name_from_unicode(0x1_0041), "A");
    assert_eq!(fxft_adobe_name_from_unicode(0xffff_0020), "space");
}

#[test]
fn uni_and_u_names() {
    // Lower case digits are not hexadecimal here.
    assert_eq!(fxft_unicode_from_adobe_name("uni00e9"), 0);
    assert_eq!(fxft_unicode_from_adobe_name("uni00E9"), 0xe9);
    assert_eq!(fxft_unicode_from_adobe_name("u00e9"), 0);
    // Five and more digits after `uni` are no `uni` name, but `uni` is no
    // `u` name either, since `n` is no digit.
    assert_eq!(fxft_unicode_from_adobe_name("uni00410042"), 0);
    assert_eq!(fxft_unicode_from_adobe_name("uni00410"), 0);
    // Four to six digits after `u`; seven are too many.
    assert_eq!(fxft_unicode_from_adobe_name("uFFFF"), 0xffff);
    assert_eq!(fxft_unicode_from_adobe_name("uFFFFF"), 0xf_ffff);
    assert_eq!(fxft_unicode_from_adobe_name("uFFFFFF"), 0xff_ffff);
    assert_eq!(fxft_unicode_from_adobe_name("uFFFFFFF"), 0);
    assert_eq!(fxft_unicode_from_adobe_name("u123.alt"), VARIANT_BIT);
    // A dot right after the digits makes a variant, even with nothing
    // after it.
    assert_eq!(fxft_unicode_from_adobe_name("uni0041."), 0x41 | VARIANT_BIT);
    assert_eq!(fxft_unicode_from_adobe_name("u0041."), 0x41 | VARIANT_BIT);
    assert_eq!(
        fxft_unicode_from_adobe_name("u10FFFF.x.y"),
        0x10_ffff | VARIANT_BIT
    );
    // `u` alone is the letter.
    assert_eq!(fxft_unicode_from_adobe_name("u"), 0x75);
    assert_eq!(fxft_unicode_from_adobe_name("udieresis"), 0xfc);
}

#[test]
fn suffixes_after_a_dot() {
    // The name up to the first dot is looked up; an unknown one gives the
    // variant bit alone.
    assert_eq!(
        fxft_unicode_from_adobe_name("A.swash.alt"),
        0x41 | VARIANT_BIT
    );
    assert_eq!(fxft_unicode_from_adobe_name("a.sc"), 0x61 | VARIANT_BIT);
    assert_eq!(fxft_unicode_from_adobe_name("nonesuch.alt"), VARIANT_BIT);
    assert_eq!(fxft_unicode_from_adobe_name("A."), 0x41 | VARIANT_BIT);
    // A dot at the start does not count; the whole name is looked up.
    assert_eq!(fxft_unicode_from_adobe_name(".notdef"), 0);
    assert_eq!(fxft_unicode_from_adobe_name(".A"), 0);
    assert_eq!(fxft_unicode_from_adobe_name("."), 0);
    assert_eq!(fxft_unicode_from_adobe_name(".."), VARIANT_BIT);
}

#[test]
fn names_as_bytes() {
    // The name is a C string: it ends at a zero byte.
    assert_eq!(fxft_unicode_from_adobe_name(b"A\0B"), 0x41);
    assert_eq!(fxft_unicode_from_adobe_name(b"uni0041\0.alt"), 0x41);
    assert_eq!(fxft_unicode_from_adobe_name(b"\0A"), 0);
    // Bytes above 0x7F match nothing, not even the letter they are with
    // the high bit taken off.
    assert_eq!(fxft_unicode_from_adobe_name([b'A' | 0x80]), 0);
    assert_eq!(
        fxft_unicode_from_adobe_name([b's', b'p', b'a', b'c', b'e' | 0x80]),
        0
    );
    assert_eq!(fxft_unicode_from_adobe_name("\u{e9}"), 0);
    assert_eq!(ft_get_adobe_glyph_index(b""), 0);
    assert_eq!(ft_get_adobe_glyph_index(b"space"), 0x20);
    assert_eq!(ft_get_adobe_glyph_index(b"spac"), 0);
    assert_eq!(ft_get_adobe_glyph_index(b"spacex"), 0);
}
