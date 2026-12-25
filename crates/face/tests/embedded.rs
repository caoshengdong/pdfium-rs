// Copyright 2019 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The fonts PDFium embeds, through the methods `CFX_Face` has: they open,
//! every glyph gives an outline and an advance, the multiple master fonts
//! follow their weight and width, and the values PDFium computes from a
//! face are those of core/fxge/cfx_face.cpp.

mod common;

use face::{
    ADOBE_ENCODING_STANDARD, CharMapIdPair, Face, FixedMatrix, FontEncoding, FontFormat, Outline, OutlineSink,
    PLATFORM_ADOBE, PLATFORM_WINDOWS, Vector, WINDOWS_ENCODING_UNICODE, normalize_font_metric,
};
use fxcrt::Rect;

fn standard_font(index: usize) -> Face {
    common::open(fontdata::standard_font_data(index).expect("a standard font")).expect("the font opens")
}

fn generic_sans() -> Face {
    common::open(fontdata::generic_sans_font_data()).expect("the font opens")
}

fn generic_serif() -> Face {
    common::open(fontdata::generic_serif_font_data()).expect("the font opens")
}

/// Twice the area an outline encloses, curves flattened: holes count
/// against it.
fn doubled_area(outline: &Outline) -> i64 {
    struct Area {
        start: Vector,
        at: Vector,
        sum: i64,
    }
    impl Area {
        fn edge(&mut self, to: Vector) {
            self.sum += self.at.x * to.y - to.x * self.at.y;
            self.at = to;
        }
        fn close(&mut self) {
            let start = self.start;
            self.edge(start);
        }
    }
    impl OutlineSink for Area {
        fn move_to(&mut self, to: Vector) {
            self.close();
            self.start = to;
            self.at = to;
        }
        fn line_to(&mut self, to: Vector) {
            self.edge(to);
        }
        fn conic_to(&mut self, control: Vector, to: Vector) {
            let from = self.at;
            for i in 1..=16 {
                let (a, b) = (16 - i, i);
                self.edge(Vector::new(
                    (a * a * from.x + 2 * a * b * control.x + b * b * to.x) / 256,
                    (a * a * from.y + 2 * a * b * control.y + b * b * to.y) / 256,
                ));
            }
        }
        fn cubic_to(&mut self, control1: Vector, control2: Vector, to: Vector) {
            let from = self.at;
            for i in 1..=16 {
                let (a, b) = (16 - i, i);
                let at = |p0: i64, p1: i64, p2: i64, p3: i64| {
                    (a * a * a * p0 + 3 * a * a * b * p1 + 3 * a * b * b * p2 + b * b * b * p3) / 4096
                };
                self.edge(Vector::new(
                    at(from.x, control1.x, control2.x, to.x),
                    at(from.y, control1.y, control2.y, to.y),
                ));
            }
        }
    }
    let mut area = Area { start: Vector::new(0, 0), at: Vector::new(0, 0), sum: 0 };
    outline.decompose(&mut area).expect("a valid outline");
    area.close();
    area.sum.abs()
}

#[test]
fn all_16_embedded_fonts_open() {
    let glyphs = [244, 244, 244, 244, 230, 230, 230, 230, 230, 230, 230, 230, 191, 203];
    assert_eq!(fontdata::NUM_STANDARD_FONTS, glyphs.len());
    for (index, count) in glyphs.into_iter().enumerate() {
        let face = standard_font(index);
        assert_eq!(face.font_format(), FontFormat::Cff, "font {index}");
        assert_eq!(face.get_font_format().as_bytes(), b"CFF");
        assert_eq!(face.get_glyph_count(), count, "font {index}");
        assert_eq!(face.get_units_per_em(), 1000);
        assert_eq!(face.get_num_faces(), 1);
        assert!(face.is_scalable() && face.has_glyph_names() && !face.is_tt_ot() && !face.is_tricky());
        assert!(!face.has_multiple_masters() && !face.is_cid_keyed());
        // Courier in four styles, then Helvetica, then Times; the second of
        // each is bold, the third bold and slanted, the fourth slanted. The
        // Courier ones have no italic angle, and none says that it is of
        // fixed pitch: so the fonts are, and so FreeType reports them.
        assert_eq!(face.is_bold(), index < 12 && matches!(index % 4, 1 | 2), "font {index}");
        assert_eq!(face.is_italic(), (4..12).contains(&index) && matches!(index % 4, 2 | 3), "font {index}");
        assert!(!face.is_fixed_width(), "font {index}");
        assert!(face.get_sfnt_table(0).is_none() && face.get_os2().is_none() && face.can_embed());
    }
    for (face, family, ps_name) in [
        (generic_sans(), "Chrome Sans MM", "ChromeSansMM"),
        (generic_serif(), "Chrome Serif MM", "ChromeSerifMM"),
    ] {
        assert_eq!(face.font_format(), FontFormat::Type1);
        assert_eq!(face.get_font_format().as_bytes(), b"Type 1");
        assert_eq!(face.get_glyph_count(), 230);
        assert_eq!(face.get_family_name().as_bytes(), family.as_bytes());
        assert_eq!(face.get_style_name().as_bytes(), b"Regular");
        assert_eq!(face.get_postscript_name().as_bytes(), ps_name.as_bytes());
        assert!(face.is_scalable() && face.has_glyph_names() && face.has_multiple_masters() && !face.is_tt_ot());
    }
    // There is no second font in any of them.
    for (name, data) in common::embedded_fonts() {
        assert!(Face::new(data, 1, common::unicode_from_name).is_none(), "{name}");
    }
}

#[test]
fn every_glyph_gives_an_outline_and_an_advance() {
    let mut glyphs = 0;
    let mut with_outline = 0;
    let slanted = FixedMatrix { xx: 0x10000, xy: 0x3000, yx: 0, yy: 0x10000 };
    for (name, data) in common::embedded_fonts() {
        let face = common::open(data).expect(name);
        for glyph_index in 0..face.get_glyph_count() as u32 {
            let glyph = face.load_glyph(glyph_index).unwrap_or_else(|| panic!("{name} glyph {glyph_index}"));
            let outline = &glyph.outline;
            glyphs += 1;
            assert!((0..=3000).contains(&glyph.metrics.hori_advance), "{name} glyph {glyph_index}");
            assert_eq!(outline.points.len(), outline.tags.len());
            assert_eq!(outline.contours.last().map_or(0, |end| end + 1), outline.points.len());
            assert!(outline.contours.windows(2).all(|w| w[0] < w[1]));
            assert_eq!(outline.segments().is_some(), outline.decompose(&mut Nothing).is_ok());
            assert!(outline.segments().is_some(), "{name} glyph {glyph_index}");
            if !outline.is_empty() {
                with_outline += 1;
                assert!(glyph.metrics.width > 0 || glyph.metrics.height > 0, "{name} glyph {glyph_index}");
            }
            // The same outline at 64 pixels to the em, where PDFium makes
            // its paths: 64 * 64 units to the em.
            let scaled = face.load_glyph_outline(glyph_index, 0, false, 0).expect("the path outline");
            assert_eq!(scaled.points.len(), outline.points.len());
            assert_eq!(scaled.contours, outline.contours);
            for (p, q) in outline.points.iter().zip(&scaled.points) {
                // 4.096 units for a font unit, rounded.
                assert!((q.x - p.x * 4096 / 1000).abs() <= 1 && (q.y - p.y * 4096 / 1000).abs() <= 1);
            }
            // Slanted and emboldened, and through a matrix.
            let styled = face.load_glyph_outline(glyph_index, -21, false, 80).expect("the styled outline");
            assert_eq!(styled.points.len(), outline.points.len());
            let transformed = face.load_glyph_scaled(glyph_index, 12, 12, Some(&slanted)).expect("a scaled glyph");
            assert_eq!(transformed.outline.points.len(), outline.points.len());
        }
    }
    assert_eq!(glyphs, 4 * 244 + 8 * 230 + 191 + 203 + 2 * 230);
    // All but the spaces and `.notdef`s have something to draw.
    assert!(with_outline > glyphs - 60, "{with_outline} of {glyphs}");
}

struct Nothing;

impl OutlineSink for Nothing {
    fn move_to(&mut self, _: Vector) {}
    fn line_to(&mut self, _: Vector) {}
    fn conic_to(&mut self, _: Vector, _: Vector) {}
    fn cubic_to(&mut self, _: Vector, _: Vector, _: Vector) {}
}

#[test]
fn helvetica_stand_in() {
    // Values FreeType gives (tests/data/ft/FoxitSans.cff.txt).
    let face = standard_font(4);
    assert_eq!(face.get_family_name().as_bytes(), b"Chrom Sans OTF");
    assert_eq!(face.get_style_name().as_bytes(), b"Regular");
    assert_eq!(face.get_postscript_name().as_bytes(), b"ChromSansOTF");
    assert_eq!(face.get_ascender(), 945);
    assert_eq!(face.get_descender(), -225);
    assert_eq!(face.get_height(), 1200);
    assert_eq!(face.get_underline_position(), -100);
    assert_eq!(face.get_underline_thickness(), 50);
    // FX_RECT(xMin, yMin, xMax, yMax).
    assert_eq!(face.get_bbox(), Rect::new(-166, -225, 1000, 945));
    assert!(!face.is_fixed_width());

    // Character maps: Unicode made from the glyph names, then the font's
    // own encoding.
    assert_eq!(face.get_char_map_count(), 2);
    assert_eq!(face.get_char_map_id_pair_by_index(0), CharMapIdPair::WINDOWS_UNICODE);
    assert_eq!(face.get_char_map_platform_id_by_index(0), PLATFORM_WINDOWS);
    assert_eq!(face.get_char_map_encoding_id_by_index(0), WINDOWS_ENCODING_UNICODE);
    assert_eq!(face.get_char_map_encoding_by_index(0), FontEncoding::Unicode);
    assert_eq!(
        face.get_char_map_id_pair_by_index(1),
        CharMapIdPair { platform_id: PLATFORM_ADOBE, encoding_id: ADOBE_ENCODING_STANDARD }
    );
    assert_eq!(face.get_char_map_encoding_by_index(1), FontEncoding::AdobeStandard);
    assert_eq!(face.get_current_char_map(), Some(0));
    assert_eq!(face.get_current_char_map_encoding(), Some(FontEncoding::Unicode));
    assert_eq!(face.get_char_index(u32::from(b'A')), 1);
    assert_eq!(face.get_char_index(u32::from(b'a')), 63);
    assert_eq!(face.get_char_index(0x4E00), 0);
    assert_eq!(face.get_name_index(b"A"), 1);
    assert_eq!(face.get_name_index(b"a"), 63);
    assert_eq!(face.get_name_index(b"no.such.glyph"), 0);
    assert_eq!(face.get_glyph_name(1).as_bytes(), b"A");
    assert_eq!(face.get_glyph_name(0).as_bytes(), b".notdef");
    assert_eq!(face.get_glyph_name(230).as_bytes(), b"");
    assert_eq!(face.glyph_name(230), None);

    // FT_Select_Charmap and FT_Set_Charmap.
    assert!(!face.select_char_map(FontEncoding::Symbol));
    assert!(!face.select_char_map(FontEncoding::AppleRoman));
    assert!(!face.select_char_map(FontEncoding::None));
    assert_eq!(face.get_current_char_map(), Some(0));
    assert!(face.select_char_map(FontEncoding::AdobeStandard));
    assert_eq!(face.get_current_char_map(), Some(1));
    assert_eq!(face.get_char_index(u32::from(b'A')), 1);
    // quotesingle is 39 in Unicode and 169 in StandardEncoding, where 39 is
    // quoteright.
    let quotesingle = face.get_name_index(b"quotesingle");
    let quoteright = face.get_name_index(b"quoteright");
    assert!(quotesingle != 0 && quoteright != 0);
    assert_eq!(face.get_char_index(39), quoteright);
    assert_eq!(face.get_char_index(169), quotesingle);
    assert_eq!(face.get_char_index(256), 0);
    assert!(!face.set_char_map(None));
    assert!(!face.set_char_map(Some(2)));
    assert_eq!(face.get_current_char_map(), Some(1));
    assert!(face.select_char_map(FontEncoding::Unicode));
    assert_eq!(face.get_char_index(39), quotesingle);
    face.set_char_map_by_index(1);
    assert_eq!(face.get_current_char_map_encoding(), Some(FontEncoding::AdobeStandard));

    // GetCharCodesAndIndices.
    let pairs = face.get_char_codes_and_indices(0xFF);
    assert_eq!(pairs.len(), 149);
    assert_eq!((pairs[0].char_code, pairs[0].glyph_index), (32, 203));
    assert!(pairs.windows(2).all(|w| w[0].char_code < w[1].char_code));
    assert!(pairs.iter().all(|p| p.glyph_index != 0 && face.get_char_index(p.char_code) == p.glyph_index));
    assert_eq!(face.get_char_codes_and_indices(40).len(), 9);
    assert!(face.get_char_codes_and_indices(31).is_empty());
    face.set_char_map_by_index(0);
    let pairs = face.get_char_codes_and_indices(0x10FFFF);
    assert_eq!(pairs.len(), 235);
    assert!(pairs.windows(2).all(|w| w[0].char_code < w[1].char_code));
    assert!(pairs.iter().all(|p| face.get_char_index(p.char_code) == p.glyph_index));
}

#[test]
fn glyph_names_go_both_ways() {
    for (name, data) in common::embedded_fonts() {
        let face = common::open(data).expect(name);
        for glyph_index in 0..face.get_glyph_count() as u32 {
            let glyph_name = face.glyph_name(glyph_index).expect("a name").to_vec();
            assert!(!glyph_name.is_empty(), "{name} glyph {glyph_index}");
            // The first glyph of that name; these fonts have no two glyphs
            // of one name.
            assert_eq!(face.get_name_index(&glyph_name), glyph_index, "{name} glyph {glyph_index}");
        }
        assert_eq!(face.get_name_index(b".notdef"), 0);
    }
}

#[test]
fn metrics_as_pdfium_computes_them() {
    // NormalizeFontMetric rounds, EmAdjust cuts.
    assert_eq!(normalize_font_metric(1024, 2048), 500);
    assert_eq!(normalize_font_metric(1025, 2048), 500);
    assert_eq!(normalize_font_metric(1027, 2048), 501);
    assert_eq!(normalize_font_metric(-1027, 2048), -500);
    assert_eq!(normalize_font_metric(77, 0), 77);
    assert_eq!(normalize_font_metric(i64::MAX, 0), i32::MAX);

    // "A" of the Helvetica stand-in.
    let face = standard_font(4);
    let glyph = face.load_glyph(1).expect("glyph A");
    let m = glyph.metrics;
    // The box of the outline, y up.
    let cbox = glyph.outline.get_cbox();
    assert_eq!((m.hori_bearing_x, m.hori_bearing_y), (cbox.x_min, cbox.y_max));
    assert_eq!((m.width, m.height), (cbox.x_max - cbox.x_min, cbox.y_max - cbox.y_min));
    assert_eq!(face.em_adjust(1234), 1234);
    assert_eq!(face.get_glyph_tt_width(&glyph), m.hori_advance as i32);
    assert_eq!(face.get_glyph_width(1, 0, 0, false), m.hori_advance as i32);
    assert_eq!(face.get_glyph_width(5000, 0, 0, false), 0);
    let (left, top) = (m.hori_bearing_x as i32, m.hori_bearing_y as i32);
    let (right, bottom) = (left + m.width as i32, top - m.height as i32);
    assert_eq!(face.get_glyph_bbox(&glyph), Rect::new(left, top, right, bottom));
    assert_eq!(face.get_font_glyph_bbox(1), Some(Rect::new(left, bottom, right, top)));
    assert_eq!(face.get_font_glyph_bbox(5000), None);
    assert_eq!(face.get_char_bbox(1), Rect::new(left, top + top / 64, right, bottom));
    assert_eq!(face.get_char_bbox(5000), Rect::default());
    assert_eq!(face.em_adjust(-7), -7);
}

#[test]
fn multiple_master_axes() {
    let sans = generic_sans().get_mm_var().expect("axes");
    assert_eq!(sans.num_designs, 4);
    let axes: Vec<(&[u8], i64, i64, i64)> =
        sans.axis.iter().map(|a| (a.name.as_bytes(), a.minimum >> 16, a.def >> 16, a.maximum >> 16)).collect();
    assert_eq!(axes, [(&b"Weight"[..], 50, 469, 1450), (&b"Width"[..], 50, 819, 1450)]);
    let serif = generic_serif().get_mm_var().expect("axes");
    let axes: Vec<(&[u8], i64, i64, i64)> =
        serif.axis.iter().map(|a| (a.name.as_bytes(), a.minimum >> 16, a.def >> 16, a.maximum >> 16)).collect();
    assert_eq!(axes, [(&b"Weight"[..], 110, 300, 790), (&b"Width"[..], 100, 600, 900)]);

    // The fonts PDFium embeds for the standard 14 have no designs.
    let face = standard_font(4);
    assert!(face.get_mm_var().is_none());
    assert!(!face.set_mm_design_coordinates(&[400, 500]));
    assert!(face.get_mm_weight_vector().is_empty() && face.get_mm_bbox().is_none());
    face.adjust_variation_params(1, 500, 700);
    assert_eq!(face.get_glyph_width(1, 500, 700, true), face.get_glyph_width(1, 0, 0, false));
}

#[test]
fn multiple_master_fonts_follow_weight_and_width() {
    for (label, face) in [("sans", generic_sans()), ("serif", generic_serif())] {
        let mm = face.get_mm_var().expect("axes");
        let range = |axis: usize, k: i64| {
            let (min, max) = (mm.axis[axis].minimum >> 16, mm.axis[axis].maximum >> 16);
            min + (max - min) * k / 5
        };
        let default_weight = mm.axis[0].def >> 16;
        let default_width = mm.axis[1].def >> 16;
        let letters: Vec<u32> = [&b"H"[..], b"I", b"l", b"o", b"n", b"B", b"e", b"zero", b"ampersand"]
            .iter()
            .map(|n| face.get_name_index(n))
            .collect();
        assert!(letters.iter().all(|&g| g != 0));

        // The weight vector adds up to one, and is the font's own before
        // any design is set.
        let own = face.get_mm_weight_vector();
        assert_eq!(own.len(), 4);
        assert!((own.iter().map(|&w| i64::from(w)).sum::<i64>() - 0x10000).abs() <= 4, "{label} {own:?}");

        // Heavier: more ink in every letter, at the same width setting.
        let mut last_ink = vec![0i64; letters.len()];
        let mut last_stem = 0;
        for k in 0..=5 {
            assert!(face.set_mm_design_coordinates(&[range(0, k), default_width]));
            let weights = face.get_mm_weight_vector();
            assert!((weights.iter().map(|&w| i64::from(w)).sum::<i64>() - 0x10000).abs() <= 4);
            for (i, &g) in letters.iter().enumerate() {
                let glyph = face.load_glyph(g).expect("a glyph");
                let ink = doubled_area(&glyph.outline);
                assert!(ink > last_ink[i], "{label} weight step {k} glyph {g}: {ink} after {}", last_ink[i]);
                last_ink[i] = ink;
            }
            // The stem of "l" in the sans font is all of the glyph.
            if label == "sans" {
                let stem = face.load_glyph(letters[2]).expect("a glyph").metrics.width;
                assert!(stem > last_stem, "{label} weight step {k}: stem {stem} after {last_stem}");
                last_stem = stem;
            }
            // Stems as the font's Private dictionary has them.
            let std_vw = face.get_mm_private(b"StdVW").expect("StdVW");
            assert_eq!(std_vw.len(), 1);
            assert!(std_vw[0] > 0);
        }
        let light = {
            face.set_mm_design_coordinates(&[range(0, 0), default_width]);
            face.get_mm_private(b"StdVW").expect("StdVW")[0]
        };
        let heavy = {
            face.set_mm_design_coordinates(&[range(0, 5), default_width]);
            face.get_mm_private(b"StdVW").expect("StdVW")[0]
        };
        assert!(heavy > light, "{label}: StdVW {light} to {heavy}");

        // Wider: longer advances and wider letters, at the same weight.
        let mut last_advance = vec![0i64; letters.len()];
        let mut last_width = vec![0i64; letters.len()];
        let mut last_bbox_width = 0;
        for k in 0..=5 {
            assert!(face.set_mm_design_coordinates(&[default_weight, range(1, k)]));
            for (i, &g) in letters.iter().enumerate() {
                let m = face.load_glyph(g).expect("a glyph").metrics;
                assert!(m.hori_advance > last_advance[i], "{label} width step {k} glyph {g}");
                last_advance[i] = m.hori_advance;
                // "I" and "l" are stems: they move, they do not widen.
                if i != 1 && i != 2 {
                    assert!(m.width > last_width[i], "{label} width step {k} glyph {g}");
                    last_width[i] = m.width;
                }
            }
            let bbox = face.get_mm_bbox().expect("the blended bounding box");
            assert!(bbox.right - bbox.left > last_bbox_width, "{label} width step {k}");
            last_bbox_width = bbox.right - bbox.left;
        }

        // Coordinates beyond an axis count as its ends.
        face.set_mm_design_coordinates(&[range(0, 0), range(1, 5)]);
        let at_ends = face.get_mm_weight_vector();
        face.set_mm_design_coordinates(&[-5000, 100_000]);
        assert_eq!(face.get_mm_weight_vector(), at_ends);
        // Missing coordinates leave the font's own vector in the middle of
        // nothing: one coordinate is not a design of two axes, but it does
        // not fail either.
        assert!(face.set_mm_design_coordinates(&[default_weight]));
        assert_eq!(face.get_mm_weight_vector().len(), 4);
    }
}

#[test]
fn adjust_variation_params_reaches_the_width_asked_for() {
    // What FreeType gives for the same calls (the `adjust` lines of
    // tests/data/ft/FoxitSansMM.pfb.txt).
    let face = generic_sans();
    assert_eq!(face.get_glyph_width(36, 0, 0, true), 677);
    assert_eq!(face.get_glyph_width(36, 0, 400, true), 656);
    assert_eq!(face.get_glyph_width(36, 500, 400, true), 500);
    assert_eq!(face.get_glyph_width(36, 722, 700, true), 722);
    // Narrower and wider than the font can be.
    assert_eq!(face.get_glyph_width(68, 300, 900, true), 385);
    assert_eq!(face.get_glyph_width(68, 1200, 300, true), 910);
    assert_eq!(face.get_glyph_width(50, 600, 1900, true), 600);
    // Without the adjustment the design stays as the last call left it.
    assert_eq!(face.get_glyph_width(50, 0, 0, false), 600);

    // Any width between the ends of the axis is reached within a
    // thousandth of an em or two, for both fonts.
    for face in [generic_sans(), generic_serif()] {
        let mm = face.get_mm_var().expect("axes");
        let glyph = face.get_name_index(b"n");
        for weight in [300, 400, 500, 700] {
            let width_at = |param: i64| {
                face.set_mm_design_coordinates(&[i64::from(weight), param]);
                face.get_glyph_width(glyph, 0, 0, false)
            };
            let narrowest = width_at(mm.axis[1].minimum >> 16);
            let widest = width_at(mm.axis[1].maximum >> 16);
            assert!(narrowest < widest);
            for dest_width in (narrowest..=widest).step_by(37) {
                let width = face.get_glyph_width(glyph, dest_width, weight, true);
                assert!((width - dest_width).abs() <= 2, "weight {weight}: asked {dest_width}, got {width}");
            }
        }
    }
}

#[test]
fn emboldening_and_slanting() {
    let face = standard_font(4);
    let glyph_index = face.get_name_index(b"H");
    let plain = face.load_glyph_outline(glyph_index, 0, false, 0).expect("an outline");
    let plain_box = plain.get_cbox();

    // FT_Outline_Embolden grows the outline by the strength in all, and
    // keeps its lower left corner.
    let bold = face.load_glyph_outline(glyph_index, 0, false, 128).expect("an outline");
    let bold_box = bold.get_cbox();
    assert_eq!((bold_box.x_min, bold_box.y_min), (plain_box.x_min, plain_box.y_min));
    assert_eq!(bold_box.x_max - plain_box.x_max, 128);
    assert_eq!(bold_box.y_max - plain_box.y_max, 128);
    assert!(doubled_area(&bold) > doubled_area(&plain));
    // A level that is not positive is not applied.
    assert_eq!(face.load_glyph_outline(glyph_index, 0, false, -50).expect("an outline").points, plain.points);

    // A slant of 21 hundredths: x grows with y, y stays.
    let slanted = face.load_glyph_outline(glyph_index, -21, false, 0).expect("an outline");
    for (p, q) in plain.points.iter().zip(&slanted.points) {
        assert_eq!(q.y, p.y);
        assert!((q.x - (p.x + p.y * 21 / 100)).abs() <= 1, "{p:?} {q:?}");
    }
    // In vertical writing the slant is on y.
    let slanted = face.load_glyph_outline(glyph_index, -21, true, 0).expect("an outline");
    for (p, q) in plain.points.iter().zip(&slanted.points) {
        assert_eq!(q.x, p.x);
        assert!((q.y - (p.y - p.x * 21 / 100)).abs() <= 1, "{p:?} {q:?}");
    }
}

#[test]
fn synthetic_sfnt_fonts() {
    let ttf = common::synthetic_truetype();
    let face = Face::new(ttf.clone(), 0, common::unicode_from_name).expect("the font opens");
    assert_eq!(face.font_format(), FontFormat::TrueType);
    assert!(face.is_tt_ot() && face.is_scalable() && face.has_glyph_names() && !face.is_bold());
    assert_eq!(face.get_family_name().as_bytes(), b"Face Test");
    assert_eq!(face.get_postscript_name().as_bytes(), b"FaceTest-Regular");
    assert_eq!((face.get_ascender(), face.get_descender(), face.get_height()), (800, -200, 1090));
    assert_eq!(face.get_bbox(), Rect::new(-200, -100, 730, 1050));
    assert_eq!(face.get_glyph_count(), 5);

    // The tables, by tag; tag 0 is the file.
    assert_eq!(face.get_sfnt_table(0), Some(&ttf[..]));
    assert_eq!(face.get_data(), &ttf[..]);
    assert_eq!(face.get_sfnt_table(u32::from_be_bytes(*b"head")).map(<[u8]>::len), Some(54));
    assert_eq!(face.get_sfnt_table(u32::from_be_bytes(*b"OS/2")).map(<[u8]>::len), Some(86));
    assert!(face.get_sfnt_table(u32::from_be_bytes(*b"GSUB")).is_none());

    // OS/2.
    let os2 = face.get_os2().expect("OS/2");
    assert_eq!((os2.version, os2.us_weight_class, os2.fs_type, os2.fs_selection), (1, 400, 8, 0x40));
    assert_eq!(face.get_os2_panose(), Some([2, 11]));
    assert_eq!(face.get_os2_unicode_range(), Some([0x8000_00AF, 0x1000_204A, 8, 1]));
    assert_eq!(face.get_os2_code_page_range(), Some([0x2000_0093, 0x8000_0000]));
    assert_eq!(face.get_fs_type_flags(), 8);
    assert!(face.can_embed());

    // Character maps: Macintosh Roman and Windows Unicode; the latter is
    // the one in force.
    assert_eq!(face.get_char_map_count(), 2);
    assert_eq!(face.get_char_map_id_pair_by_index(0), CharMapIdPair::MAC_ROMAN);
    assert_eq!(face.get_char_map_id_pair_by_index(1), CharMapIdPair::WINDOWS_UNICODE);
    assert_eq!(face.get_current_char_map(), Some(1));
    assert_eq!(face.get_char_index(0x42), 2);
    assert!(face.select_char_map(FontEncoding::AppleRoman));
    assert_eq!(face.get_current_char_map(), Some(0));
    assert_eq!(face.get_char_index(0x43), 3);
    let codes: Vec<(u32, u32)> =
        face.get_char_codes_and_indices(0xFFFF).iter().map(|c| (c.char_code, c.glyph_index)).collect();
    assert_eq!(codes, [(0x41, 1), (0x42, 2), (0x43, 3)]);

    // Names from `post`.
    let names: Vec<Vec<u8>> = (0..5).map(|g| face.glyph_name(g).expect("a name").to_vec()).collect();
    assert_eq!(names, [&b".notdef"[..], b"A", b"B", b"comp.alt", b"C"]);
    assert_eq!(face.get_name_index(b"comp.alt"), 3);

    // The square, and its width in thousandths of an em.
    let glyph = face.load_glyph(1).expect("a glyph");
    let points: Vec<(i64, i64)> = glyph.outline.points.iter().map(|p| (p.x, p.y)).collect();
    assert_eq!(points, [(100, 0), (100, 700), (500, 700), (500, 0)]);
    assert_eq!(glyph.metrics.hori_advance, 600);
    assert_eq!(face.get_glyph_width(1, 0, 0, false), 600);
    assert_eq!(face.get_font_glyph_bbox(1), Some(Rect::new(100, 0, 500, 700)));
    // The composite has the metrics of the square, and three contours.
    let glyph = face.load_glyph(3).expect("a glyph");
    assert_eq!((glyph.metrics.hori_advance, glyph.outline.contours.len()), (600, 3));
    // At 10 pixels to the em: 26.6 pixels.
    let glyph = face.load_glyph_scaled(1, 10, 10, None).expect("a glyph");
    let points: Vec<(i64, i64)> = glyph.outline.points.iter().map(|p| (p.x, p.y)).collect();
    assert_eq!(points, [(64, 0), (64, 448), (320, 448), (320, 0)]);
    assert_eq!(glyph.metrics.hori_advance, 384);

    // A collection: its second font is the bold one.
    let ttc = common::synthetic_collection();
    let face = Face::new(ttc.clone(), 1, common::unicode_from_name).expect("the font opens");
    assert_eq!(face.get_num_faces(), 2);
    assert!(face.is_bold());
    assert_eq!(face.get_family_name().as_bytes(), b"Face Test Two");
    assert_eq!(face.get_style_name().as_bytes(), b"Bold");
    assert_eq!(face.get_os2().expect("OS/2").us_weight_class, 700);
    assert!(Face::new(ttc, 2, common::unicode_from_name).is_none());

    // OpenType with CFF outlines: the names and flags of the sfnt, the
    // outlines of the CFF font, the advances of `hmtx`.
    let cff = common::open(&fontdata::chromefontdata::FOXIT_SERIF_ITALIC_FONT_DATA[..]).expect("the font opens");
    let face = Face::new(common::synthetic_opentype(), 0, common::unicode_from_name).expect("the font opens");
    assert_eq!(face.font_format(), FontFormat::Cff);
    assert!(face.is_tt_ot() && face.is_bold() && face.is_italic() && face.is_fixed_width() && face.has_glyph_names());
    assert_eq!(face.get_family_name().as_bytes(), b"Face Test OT");
    assert_eq!(face.get_glyph_count(), cff.get_glyph_count());
    assert_eq!(face.get_fs_type_flags(), 0x0104);
    // FT_FSTYPE_BITMAP_EMBEDDING_ONLY is 0x0200, restricted is 0x0002.
    assert!(face.can_embed());
    assert_eq!(face.get_char_index(u32::from(b'A')), 10);
    assert_eq!(face.get_bbox(), Rect::new(-150, -220, 1100, 900));
    for glyph_index in [0u32, 1, 2, 40, 229] {
        let ours = face.load_glyph(glyph_index).expect("a glyph");
        let theirs = cff.load_glyph(glyph_index).expect("a glyph");
        assert_eq!(ours.outline.points, theirs.outline.points);
        assert_eq!(ours.metrics.hori_advance, if glyph_index == 0 { 700 } else { 333 });
        assert_eq!(face.glyph_name(glyph_index), cff.glyph_name(glyph_index));
    }
}

#[test]
fn not_fonts() {
    for data in [
        &b""[..],
        b"\0",
        b"%!PS-AdobeFont-1.0",
        b"\x80\x01\x05\0\0\0%!PS-",
        b"OTTO",
        b"ttcf\0\x01\0\0\0\0\0\x05",
        b"\0\x01\0\0\0\0\0\0\0\0\0\0",
        b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n",
        b"\x01\0\x04\x01\0\0\0\0",
        &[0xFF; 300],
        &[0; 300],
    ] {
        assert!(Face::new(data, 0, common::unicode_from_name).is_none(), "{data:?}");
    }
}
