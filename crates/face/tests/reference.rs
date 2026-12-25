// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! This crate compared with FreeType.
//!
//! `tests/data/ftdump.c` asks FreeType what PDFium asks it about a font
//! (through `CFX_Face`) and prints the answers; `common::dump` prints what
//! this crate answers in the same format. `tests/data/make_reference.sh`
//! made the files compared with here:
//!
//! * `tests/data/ft`: the dumps of the 16 fonts PDFium embeds and of the
//!   sfnt fonts `common` makes by hand, in full: every metric, every
//!   character map, every glyph name, the points of every glyph, the
//!   multiple master designs, and the outlines PDFium makes paths of,
//!   slanted and emboldened.
//! * `tests/data/ft-system`: the dumps of 16 fonts of macOS, with checksums
//!   in the place of the lines for single glyphs. The fonts themselves are
//!   read where macOS has them; a font that is missing, or is not the
//!   version the dump was made of, is left out.

mod common;

use std::path::PathBuf;

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}

fn reference(name: &str) -> String {
    let path = data_dir().join("ft").join(format!("{name}.txt"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Compares dumps with their references; all must be the same, line for
/// line.
fn check(cases: Vec<(String, String, String)>) {
    let mut failures = Vec::new();
    let mut total_same = 0;
    let mut total = 0;
    for (name, ours, theirs) in cases {
        let (same, lines, diffs) = common::compare(&ours, &theirs);
        total_same += same;
        total += lines;
        println!("{name}: {same} of {lines} lines agree");
        if same != lines || !diffs.is_empty() {
            failures.push(format!("{name}: {same} of {lines} lines agree\n{}", diffs.join("\n")));
        }
    }
    println!("all: {total_same} of {total} lines agree");
    assert!(total > 0);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn embedded_fonts_agree_with_freetype() {
    check(
        common::embedded_fonts()
            .into_iter()
            .map(|(name, data)| (name.to_string(), common::dump(name, data, 0, true), reference(name)))
            .collect(),
    );
}

#[test]
fn synthetic_fonts_agree_with_freetype() {
    let mut cases = Vec::new();
    for (name, data) in common::synthetic_fonts() {
        match name {
            "synthetic.ttc" => {
                // Two fonts; there is no third.
                for index in 0..3 {
                    cases.push((
                        format!("{name} {index}"),
                        common::dump(name, data.clone(), index, true),
                        reference(&format!("{name}.{index}")),
                    ));
                }
            }
            "synthetic.pfa" => {
                // The same font as the PFB file it is made of: FreeType
                // says the same of both.
                let pfb = reference("FoxitSerifMM.pfb").replacen("FONT FoxitSerifMM.pfb", "FONT synthetic.pfa", 1);
                cases.push((name.to_string(), common::dump(name, data, 0, true), pfb));
            }
            _ => cases.push((name.to_string(), common::dump(name, data, 0, true), reference(name))),
        }
    }
    assert_eq!(cases.len(), 6);
    check(cases);
}

#[test]
fn system_fonts_agree_with_freetype() {
    let dir = data_dir().join("ft-system");
    let manifest = std::fs::read_to_string(dir.join("manifest.txt")).expect("manifest.txt");
    let mut cases = Vec::new();
    let mut listed = 0;
    for line in manifest.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [key, index, size, checksum, path] = fields[..] else {
            panic!("manifest line: {line}");
        };
        listed += 1;
        let Ok(data) = std::fs::read(path) else {
            println!("{key}: left out, {path} is not here");
            continue;
        };
        if data.len().to_string() != size || format!("{:08x}", common::fnv(&data)) != checksum {
            println!("{key}: left out, {path} is another version of the font");
            continue;
        }
        let label = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).expect("file name");
        let data: std::rc::Rc<[u8]> = data.into();
        let ours = common::compact(&common::dump(label, data, index.parse().expect("face index"), false));
        let theirs = std::fs::read_to_string(dir.join(format!("{key}.txt"))).expect("reference dump");
        cases.push((key.to_string(), ours, theirs));
    }
    assert_eq!(listed, 16);
    println!("{} of {listed} system fonts are here to compare", cases.len());
    if !cases.is_empty() {
        check(cases);
    }
}
