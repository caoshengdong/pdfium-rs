// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/cfx_renderdevice_unittest.cpp (the text part)

use super::*;
use crate::device::DisplayListDeviceDriver;
use crate::dib::BitmapRef;
use crate::font_mgr::FontMgr;
use fxcrt::codepage::CodePage;
use fxcrt::{ByteString, PointF};
use std::cell::RefCell;
use std::rc::Rc;

fn create_device(width: i32, height: i32, format: DibFormat) -> (RenderDevice, BitmapRef) {
    let mut bitmap = DIBitmap::with_size(width, height, format).unwrap();
    bitmap.clear(0xFFFF_FFFF);
    if bitmap.is_mask_format() {
        bitmap.clear(0);
    }
    let bitmap: BitmapRef = Rc::new(RefCell::new(bitmap));
    let device = RenderDevice::create_for_bitmap(bitmap.clone(), None, false).unwrap();
    (device, bitmap)
}

fn helvetica() -> Font {
    let mut font = Font::new();
    font.load_subst_face(
        &FontMgr::new(),
        &ByteString::from("Helvetica"),
        false,
        0,
        0,
        0,
        CodePage::DefAnsi,
        false,
    );
    font
}

fn chars(font: &Font, text: &str, step: f32) -> Vec<TextCharPos> {
    text.bytes()
        .enumerate()
        .map(|(i, ch)| TextCharPos {
            origin: PointF {
                x: i as f32 * step,
                y: 0.0,
            },
            unicode: ch.into(),
            glyph_index: font.get_char_index(ch.into()),
            ..TextCharPos::default()
        })
        .collect()
}

/// Regression test for the float-cast-overflow in `draw_normal_text` with LCD
/// anti-aliasing.
#[test]
fn draw_normal_text_huge_origin() {
    let (mut device, _) = create_device(16, 16, DibFormat::Bgrx);

    let font = Font::new();
    let char_pos = TextCharPos {
        origin: PointF { x: 3.0e38, y: 0.0 },
        glyph_index: u32::MAX,
        ..TextCharPos::default()
    };

    let options = TextRenderOptions {
        native_text: false,
        ..TextRenderOptions::new(AliasingType::Lcd)
    };
    assert!(device.draw_normal_text(
        &[char_pos],
        &font,
        10.0,
        &Matrix::default(),
        0xff000000,
        &options
    ));
}

/// The rest is not in the original.
#[test]
fn text_reaches_every_format() {
    let font = helvetica();
    let text = chars(&font, "Hamburg", 7.3);
    let matrix = Matrix::new(1.0, 0.0, 0.0, -1.0, 2.4, 14.0);
    for format in [
        DibFormat::Mask8bpp,
        DibFormat::Rgb8bpp,
        DibFormat::Bgr,
        DibFormat::Bgrx,
        DibFormat::Bgra,
    ] {
        for aliasing_type in [
            AliasingType::Aliasing,
            AliasingType::AntiAliasing,
            AliasingType::Lcd,
        ] {
            for color in [0xff000000, 0x80204060] {
                let (mut device, bitmap) = create_device(60, 18, format);
                let before = bitmap.borrow().buffer().to_vec();
                let options = TextRenderOptions::new(aliasing_type);
                assert!(device.draw_normal_text(&text, &font, 12.0, &matrix, color, &options));
                let after = bitmap.borrow().buffer().to_vec();
                assert_ne!(before, after, "{format:?} {aliasing_type:?}");
            }
        }
    }
}

#[test]
fn lcd_colors_the_edges_only_when_asked() {
    let font = helvetica();
    let text = chars(&font, "il", 5.4);
    let matrix = Matrix::new(1.0, 0.0, 0.0, -1.0, 2.4, 14.0);
    let has_color = |format, aliasing_type| {
        let (mut device, bitmap) = create_device(20, 18, format);
        let options = TextRenderOptions::new(aliasing_type);
        assert!(device.draw_normal_text(&text, &font, 12.0, &matrix, 0xff000000, &options));
        let bitmap = bitmap.borrow();
        let (pixels, _) = bitmap.buffer().as_chunks::<4>();
        pixels.iter().any(|p| p[0] != p[1] || p[1] != p[2])
    };
    assert!(has_color(DibFormat::Bgrx, AliasingType::Lcd));
    assert!(!has_color(DibFormat::Bgrx, AliasingType::AntiAliasing));
    // Never where there is alpha to write.
    assert!(!has_color(DibFormat::Bgra, AliasingType::Lcd));
}

#[test]
fn large_text_is_drawn_from_paths() {
    let font = helvetica();
    let text = chars(&font, "O", 0.0);
    let matrix = Matrix::new(1.0, 0.0, 0.0, -1.0, 2.0, 55.0);
    let options = TextRenderOptions::default();
    let (mut device, bitmap) = create_device(60, 60, DibFormat::Bgrx);
    assert!(device.draw_normal_text(&text, &font, 51.0, &matrix, 0xff0000ff, &options));

    let (mut path_device, path_bitmap) = create_device(60, 60, DibFormat::Bgrx);
    let mut clip = Path::new();
    assert!(path_device.draw_text_path(
        &text,
        &font,
        51.0,
        &matrix,
        None,
        None,
        0xff0000ff,
        0,
        Some(&mut clip),
        &FillRenderOptions::default()
    ));
    assert_eq!(bitmap.borrow().buffer(), path_bitmap.borrow().buffer());
    assert!(!clip.points().is_empty());
}

#[test]
fn text_outside_of_the_clip_box() {
    let font = helvetica();
    let options = TextRenderOptions::default();
    for (x, y) in [
        (-1000.0, 10.0),
        (-3.9, 3.0),
        (15.0, 17.5),
        (1e9, 1e9),
        (-1e30, 4.0),
        (f32::NAN, f32::INFINITY),
    ] {
        for format in [DibFormat::Bgrx, DibFormat::Bgra, DibFormat::Mask8bpp] {
            let (mut device, _) = create_device(16, 16, format);
            let matrix = Matrix::new(1.0, 0.0, 0.0, -1.0, x, y);
            let text = chars(&font, "Wide text", 6.1);
            assert!(device.draw_normal_text(&text, &font, 9.0, &matrix, 0xff000000, &options));
        }
    }
}

#[test]
fn glyph_space_is_adjusted() {
    let glyph = |x: i32, device_x: f32| TextGlyphPos {
        glyph: None,
        origin: Point { x, y: 0 },
        device_origin: PointF {
            x: device_x,
            y: 0.0,
        },
    };
    // Rounded to 1, 6 and 11; the space of 5.9 looks better as 6.
    let mut glyphs = [glyph(0, 0.0), glyph(6, 5.5), glyph(11, 11.4)];
    adjust_glyph_space(&mut glyphs);
    assert_eq!([0, 5, 11], glyphs.each_ref().map(|glyph| glyph.origin.x));
    // The first and the last one are left alone, as is text at an angle.
    let mut glyphs = [glyph(0, 0.0), glyph(6, 5.5), glyph(11, 11.4)];
    glyphs[2].origin.y = 1;
    adjust_glyph_space(&mut glyphs);
    assert_eq!([0, 6, 11], glyphs.each_ref().map(|glyph| glyph.origin.x));
}

#[test]
fn display_list_records_text() {
    let driver = DisplayListDeviceDriver::new(20, 20);
    let display_list = driver.shared_display_list();
    let mut device = RenderDevice::create_with_driver(Some(Box::new(driver))).unwrap();
    let font = helvetica();
    let mut text = chars(&font, "AB", 7.0);
    text[1].unicode = 0;
    let options = TextRenderOptions::default();
    assert!(device.draw_normal_text(&text, &font, 12.0, &Matrix::default(), 0xff102030, &options));
    let (a, b) = (text[0].glyph_index, text[1].glyph_index);
    let expected = format!(
        "DrawDeviceText font=\"{}\" size=12.0000 color=0xff102030 \
         matrix=[1.0000,0.0000,0.0000,1.0000,0.0000,0.0000] \
         glyphs=[(idx={a},u=U+0041,origin=(0.0000,0.0000)) (idx={b},origin=(7.0000,0.0000))]\n",
        font.get_family_name()
    );
    assert_eq!(expected, display_list.display_list());
}
