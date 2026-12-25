// Copyright 2026 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/cfx_face_unittest.cpp

use super::*;
use face::FontEncoding;
use fontdata::{generic_sans_font_data, generic_serif_font_data, standard_font_data};

const MODES: [FontAntiAliasingMode; 3] = [
    FontAntiAliasingMode::Normal,
    FontAntiAliasingMode::Lcd,
    FontAntiAliasingMode::Mono,
];

fn assert_near(expected: f32, actual: f32) {
    assert!((expected - actual).abs() <= 0.001, "{expected} {actual}");
}

#[test]
fn built_in_generic_font_scaling() {
    let face = Face::new(generic_sans_font_data(), 0).unwrap();

    let mut subst_font = SubstFont::new();
    subst_font.set_is_built_in_generic_font();

    assert!(face.select_char_map(FontEncoding::AdobeCustom));
    let gid_x = face.get_char_index(120);
    assert_eq!(gid_x, 103);

    let unscaled_width = face.get_glyph_width(gid_x, 0, 0, Some(&subst_font));
    assert_eq!(unscaled_width, 530);

    let target_dest_width = 700;
    let scaled_width = face.get_glyph_width(gid_x, target_dest_width, 0, Some(&subst_font));
    // Integer MM design coordinate truncation yields 699 for target 700.
    assert_eq!(scaled_width, 699);

    let path_width = |dest_width, subst_font| {
        let path = face.load_glyph_path(gid_x, dest_width, false, Some(subst_font));
        path.unwrap().get_bounding_box().width()
    };
    let unscaled_path_width = path_width(0, &subst_font);
    assert_near(0.466, unscaled_path_width);
    assert_near(0.600, path_width(target_dest_width, &subst_font));

    let mut bold_subst_font = SubstFont::new();
    bold_subst_font.set_is_built_in_generic_font();
    bold_subst_font.set_weight(900);
    assert_ne!(path_width(0, &bold_subst_font), unscaled_path_width);

    let matrix = Matrix::new(12.0, 0.0, 0.0, 12.0, 0.0, 0.0);
    let bitmap_width = |dest_width| {
        let mode = FontAntiAliasingMode::Normal;
        let glyph = face.render_glyph(
            gid_x,
            false,
            false,
            &matrix,
            dest_width,
            mode,
            Some(&subst_font),
        );
        glyph.unwrap().get_bitmap().width()
    };
    assert!(bitmap_width(target_dest_width) > bitmap_width(0));
}

#[test]
fn render_glyph_overflowing_matrix() {
    let face = Face::new(generic_sans_font_data(), 0).unwrap();

    assert!(face.select_char_map(FontEncoding::AdobeCustom));
    let glyph_index = face.get_char_index(120);
    assert!(glyph_index > 0);

    let overflow_matrices = [
        Matrix::new(12.0, 0.0, 0.0, 2.1e27, 0.0, 0.0),
        Matrix::new(2097152.0, 0.0, 0.0, 12.0, 0.0, 0.0),
        Matrix::new(12.0, 0.0, 0.0, -2_097_152.3, 0.0, 0.0),
        Matrix::new(12.0, 0.0, 0.0, f32::INFINITY, 0.0, 0.0),
        Matrix::new(12.0, 0.0, 0.0, f32::NAN, 0.0, 0.0),
    ];
    for matrix in &overflow_matrices {
        let mode = FontAntiAliasingMode::Normal;
        let glyph = face.render_glyph(glyph_index, false, false, matrix, 0, mode, None);
        assert!(glyph.is_none());
    }

    let mut subst_font = SubstFont::new();
    subst_font.set_italic_angle(-30);
    let skew_overflow = Matrix::new(2000000.0, 0.0, 1500000.0, 12.0, 0.0, 0.0);
    let glyph = face.render_glyph(
        glyph_index,
        false,
        false,
        &skew_overflow,
        0,
        FontAntiAliasingMode::Normal,
        Some(&subst_font),
    );
    assert!(glyph.is_none());
}

/// Not in the original: everything of a face that may be damaged.
fn exercise(data: Vec<u8>) {
    let Some(face) = Face::new(data, 0) else {
        return;
    };
    let mut subst_font = SubstFont::new();
    subst_font.set_weight(700);
    subst_font.set_italic_angle(-12);
    let mut generic = SubstFont::new();
    generic.set_is_built_in_generic_font();
    generic.set_weight(600);
    let _ = face.get_font_style();
    if let Some(table) = face.parse_gsub_table() {
        for gid in 0..16 {
            table.get_vertical_glyph(gid);
        }
    }
    if let Some(table) = face.parse_name_table() {
        table.get_family_names();
    }
    let _ = face.select_char_map(FontEncoding::Unicode);
    let gids = [0, 1, 2, 40, face.get_char_index(65), 65535, u32::MAX];
    let matrix = Matrix::new(12.0, 1.0, 2.0, 11.0, 0.0, 0.0);
    for gid in gids {
        for subst in [None, Some(&subst_font), Some(&generic)] {
            face.get_glyph_width(gid, 300, 500, subst);
            let _ = face.load_glyph_path(gid, 500, gid == 1, subst);
            for mode in MODES {
                let _ = face.render_glyph(gid, false, gid == 1, &matrix, 500, mode, subst);
            }
        }
    }
}

/// Not in the original.
#[test]
fn damaged_fonts_do_not_panic() {
    let resource = |name: &str| {
        std::fs::read(format!(
            "{}/tests/resources/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    };
    let fonts = [
        standard_font_data(0).unwrap().to_vec(),
        generic_sans_font_data().to_vec(),
        generic_serif_font_data().to_vec(),
        resource("fonts/Ahem.ttf"),
        resource("fonts/bug_377948405.ttf"),
        resource("NotoSansCJK/NotoSansSC-Regular.subset.otf"),
    ];
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut random = move |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % limit as u64) as usize
    };
    for font in fonts {
        exercise(font.clone());
        for round in 0..40 {
            let mut data = font.clone();
            match round % 4 {
                0 => data.truncate(random(font.len())),
                // The tables at the front matter most.
                1 => {
                    for _ in 0..8 {
                        data[random(font.len().min(512))] = random(256) as u8;
                    }
                }
                _ => {
                    for _ in 0..1 + font.len() / 400 {
                        data[random(font.len())] = random(256) as u8;
                    }
                }
            }
            exercise(data);
        }
    }
}
