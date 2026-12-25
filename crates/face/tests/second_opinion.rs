// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! sfnt fonts read a second time with the ttf-parser crate, which shares no
//! code with this one: the numbers of glyphs, the metrics, the advances,
//! the glyph names and the sizes of the outlines must be the same. Unlike
//! the comparison with FreeType (tests/reference.rs) this needs nothing
//! made beforehand, so it also reads fonts FreeType was never asked about.
//!
//! Where the two differ by design, FreeType's way is the one of this
//! crate: a composite glyph can take the advance of one of its parts
//! (USE_MY_METRICS), and a TrueType outline is moved so that its left side
//! bearing is the one of `hmtx`.

mod common;

use face::Face;
use ttf_parser::GlyphId;

struct Nothing;

impl ttf_parser::OutlineBuilder for Nothing {
    fn move_to(&mut self, _: f32, _: f32) {}
    fn line_to(&mut self, _: f32, _: f32) {}
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
    fn close(&mut self) {}
}

/// Whether a glyph of a TrueType font is made of other glyphs.
fn is_composite(face: &ttf_parser::Face, glyph_index: u32) -> bool {
    let table = |tag: &[u8; 4]| face.raw_face().table(ttf_parser::Tag::from_bytes(tag));
    let (Some(loca), Some(glyf)) = (table(b"loca"), table(b"glyf")) else {
        return false;
    };
    let i = glyph_index as usize;
    let offset = match face.tables().head.index_to_location_format {
        ttf_parser::head::IndexToLocationFormat::Short => {
            loca.get(i * 2..i * 2 + 2).map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])) * 2)
        }
        ttf_parser::head::IndexToLocationFormat::Long => {
            loca.get(i * 4..i * 4 + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
        }
    };
    offset.and_then(|o| glyf.get(o..o + 2)).is_some_and(|b| i16::from_be_bytes([b[0], b[1]]) < 0)
}

/// Compares what both say of a font. Gives the number of outlines compared
/// and the number of outlines only this crate gives.
fn compare(name: &str, data: &[u8], index: u32) -> (u32, u32) {
    let ours = Face::new(data.to_vec(), index, common::unicode_from_name).unwrap_or_else(|| panic!("{name}"));
    let theirs = ttf_parser::Face::parse(data, index).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(ours.get_glyph_count(), i32::from(theirs.number_of_glyphs()), "{name}");
    assert_eq!(ours.get_units_per_em(), theirs.units_per_em(), "{name}");
    assert_eq!(ours.is_fixed_width(), theirs.is_monospaced(), "{name}");
    assert_eq!(ours.get_num_faces() as u32, ttf_parser::fonts_in_collection(data).unwrap_or(1), "{name}");
    let tables = theirs.tables();
    assert_eq!(i32::from(ours.get_underline_thickness()), tables.post.map_or(0, |p| i32::from(p.underline_metrics.thickness)));
    if let Some(os2) = tables.os2 {
        assert_eq!(ours.get_os2().expect("OS/2").us_weight_class, os2.weight().to_number(), "{name}");
    }
    // Outlines that vary are read with every delta added when ttf-parser
    // is given no coordinates for a CFF2 font: only its other answers
    // count there.
    let is_cff2 = tables.cff2.is_some();

    let mut glyphs = 0;
    let mut only_ours = 0;
    for glyph_index in 0..u32::from(theirs.number_of_glyphs()) {
        let id = GlyphId(glyph_index as u16);
        let glyph = ours.load_glyph(glyph_index);
        if let (Some(glyph), Some(advance)) = (&glyph, theirs.glyph_hor_advance(id))
            && !is_composite(&theirs, glyph_index)
        {
            assert_eq!(glyph.metrics.hori_advance, i64::from(advance), "{name} glyph {glyph_index}");
        }
        // The names of a font with CFF outlines are those of the CFF font
        // to FreeType, those of `post` to ttf-parser.
        if let Some(theirs_name) = theirs.glyph_name(id)
            && ours.has_glyph_names()
            && tables.glyf.is_some()
        {
            assert_eq!(ours.glyph_name(glyph_index), Some(theirs_name.as_bytes()), "{name} glyph {glyph_index}");
        }
        if is_cff2 {
            continue;
        }
        match (glyph, theirs.outline_glyph(id, &mut Nothing)) {
            (Some(glyph), Some(bbox)) => {
                // The box of all points; ttf-parser places the parts of a
                // composite glyph in floating point, FreeType in 16.16.
                let m = glyph.metrics;
                let slack = if is_composite(&theirs, glyph_index) { 3 } else { 1 };
                let near = |a: i64, b: i64| (a - b).abs() <= slack;
                assert!(
                    near(m.width, i64::from(bbox.x_max) - i64::from(bbox.x_min))
                        && near(m.hori_bearing_y, i64::from(bbox.y_max))
                        && near(m.hori_bearing_y - m.height, i64::from(bbox.y_min)),
                    "{name} glyph {glyph_index}: {m:?} and {bbox:?}"
                );
                glyphs += 1;
            }
            // No outline: a space. ttf-parser also gives none for an
            // outline without area (a line), and for some composites.
            (Some(glyph), None) => {
                if !glyph.outline.is_empty() {
                    only_ours += 1;
                }
            }
            (None, _) => panic!("{name} glyph {glyph_index} does not load"),
        }
    }
    if only_ours > 0 {
        // Lines, some composites, and most glyphs of Apple's newest
        // variable fonts: FreeType gives them all, as this crate does.
        println!("{name}: {only_ours} outlines that ttf-parser does not give");
    }
    (glyphs, only_ours)
}

#[test]
fn synthetic_fonts() {
    assert_eq!(compare("synthetic.ttf", &common::synthetic_truetype(), 0), (4, 0));
    assert_eq!(compare("synthetic.ttc", &common::synthetic_collection(), 0), (4, 0));
    assert_eq!(compare("synthetic.ttc", &common::synthetic_collection(), 1), (4, 0));
    let (glyphs, only_ours) = compare("synthetic.otf", &common::synthetic_opentype(), 0);
    assert!(glyphs > 220 && only_ours == 0);
}

#[test]
fn system_fonts() {
    // The fonts of macOS that tests/reference.rs reads, where they are,
    // whatever their version.
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/ft-system/manifest.txt");
    let manifest = std::fs::read_to_string(manifest).expect("manifest.txt");
    let mut fonts = 0;
    let mut glyphs = 0;
    for line in manifest.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [key, index, _, _, path] = fields[..] else {
            panic!("manifest line: {line}");
        };
        let Ok(data) = std::fs::read(path) else {
            continue;
        };
        fonts += 1;
        glyphs += compare(key, &data, index.parse().expect("face index")).0;
    }
    println!("{fonts} system fonts, {glyphs} outlines compared");
}
