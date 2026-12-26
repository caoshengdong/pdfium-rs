// Copyright 2015 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fpdfapi/render/fpdf_render_pattern_embeddertest.cpp,
// fpdf_progressive_render_embeddertest.cpp

//! Whole pages. The checksums are those of the real PDFium (built-in fonts
//! only, `FPDF_NO_NATIVETEXT`), not of this port; the files `random_*.pdf`
//! were generated to use masks, groups, blend modes, patterns and all kinds
//! of shadings together.

use std::cell::{Cell, RefCell};
use std::fmt::Write;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fpdf_render::annot::{draw_appearance, draw_in_context};
use fpdf_render::{
    ColorScheme, DocRenderData, PageRenderOptions, RenderContext, RenderControl, RenderProgress,
    RenderStatus, render_flags, render_page_bitmap,
};
use fpdfdoc::annot::{AnnotSubtype, AppearanceMode};
use fpdfdoc::annot_list::AnnotList;
use fxcrt::stream::ReadOnlySpanStream;
use fxcrt::{ByteString, Matrix};
use fxge::device::RenderDevice;
use fxge::dib::{DIBitmap, DibFormat};
use page::docpagedata::DocPageData;
use page::page::Page;
use parser::{Array, Dictionary, Document, Name, PdfString};

const BLACK: u32 = 0xff00_0000;
const WHITE: u32 = 0xffff_ffff;
const RED: u32 = 0xffff_0000;
const GREEN: u32 = 0xff00_ff00;
const BLUE: u32 = 0xff00_00ff;
const PINK: u32 = 0xffff_00ff;

const NO_NATIVETEXT: u32 = render_flags::NO_NATIVETEXT;
const ANNOT: u32 = NO_NATIVETEXT | render_flags::ANNOT;

/// File, flags, rotation, width, height, whether with forced colours, and the
/// FNV-1a of the blue, green and red bytes.
#[rustfmt::skip]
const PAGES: &[(&str, u32, i32, i32, i32, bool, u64)] = &[
    ("alpha_composite", 0x5, 0, 450, 600, false, 0x0b28_d793_68b1_a1a9),
    ("annotation_highlight_square_with_ap", 0x5, 0, 612, 792, false, 0xee8c_8397_fa17_64a7),
    ("annotation_stamp_with_ap", 0x5, 0, 595, 842, false, 0x5397_55ac_e633_0a80),
    ("axial_shading_point_at_border_no_extend", 0x5, 0, 300, 400, false, 0x631f_1e3d_d997_b125),
    ("bug_1258968", 0x5, 0, 720, 540, false, 0x2a7b_6c69_e1bc_970f),
    ("bug_1302355", 0x5, 0, 200, 200, false, 0x3be3_5766_5f7e_2e89),
    ("bug_491_invisible", 0x5, 0, 200, 200, false, 0x44b9_9b26_5301_a7e5),
    ("bug_491_visible", 0x5, 0, 200, 200, false, 0xa196_ce53_cf13_c965),
    ("hello_world", 0x4, 0, 200, 200, false, 0x3430_2677_7d4c_dbea),
    ("hello_world", 0x6, 1, 260, 260, false, 0x0497_466f_941e_6a20),
    ("hello_world", 0x1004, 0, 200, 200, false, 0x3e51_3dd8_4415_5a18),
    ("jpeg_reduced_size", 0x5, 0, 400, 400, false, 0x69e2_60a9_ef08_b99b),
    ("jpxdecode", 0x5, 0, 88, 128, false, 0xfbcf_5991_9de4_8c25),
    ("matte", 0x5, 0, 100, 150, false, 0x4604_a28b_8a35_b931),
    ("pattern_fill", 0x5, 0, 200, 300, false, 0xa1a1_40f2_28f6_4205),
    ("pattern_fill_uncolored", 0x5, 0, 200, 300, false, 0xbf44_45f0_5100_db65),
    ("pattern_stroke", 0x5, 0, 200, 300, false, 0x7b4e_54db_2cd5_a485),
    ("pattern_stroke_uncolored", 0x5, 0, 200, 300, false, 0x4ca5_58c1_975a_0685),
    ("radial_shading_point_at_border_no_extend", 0x5, 0, 300, 400, false, 0x5d13_f6aa_ea84_d671),
    ("random_1", 0x5, 0, 200, 200, false, 0x0e09_c4c3_010d_e818),
    ("random_2", 0x5, 0, 200, 200, false, 0xd3cd_93f6_be51_5d68),
    ("random_3", 0x5, 0, 120, 150, false, 0x6628_4664_546f_7e13),
    ("shade", 0x5, 0, 400, 900, false, 0x8e6e_c5ac_26c1_746d),
    ("shade-tensor", 0x5, 0, 200, 500, false, 0x70f1_35c9_b931_816b),
    ("transfer_function", 0x5, 0, 200, 300, false, 0x4d42_1444_8647_ec75),
    ("type3", 0x5, 0, 200, 150, false, 0xba7a_77be_c981_593d),
    ("shade", 0x5, 1, 900, 400, false, 0xc43b_ef45_0615_4499),
    ("shade", 0xd, 2, 280, 630, false, 0xb03b_032f_d50f_6e01),
    ("shade", 0x7005, 3, 900, 400, false, 0x2b2d_d571_033d_78d7),
    ("type3", 0x5, 1, 150, 200, false, 0x67dd_ac3b_ef9e_ddf7),
    ("type3", 0xd, 2, 140, 105, false, 0x964c_ee00_b22e_b2fd),
    ("type3", 0x7005, 3, 240, 320, false, 0xbd9e_7bb6_aa29_b104),
    ("pattern_fill", 0x5, 1, 300, 200, false, 0x427c_70fa_2f2f_cc85),
    ("pattern_fill", 0xd, 2, 140, 210, false, 0x886b_06a6_bef0_47e5),
    ("pattern_fill", 0x7005, 3, 480, 320, false, 0x074d_0ced_0571_2f7d),
    ("jpxdecode", 0x5, 1, 128, 88, false, 0xc2b3_b367_8a3a_5225),
    ("jpxdecode", 0xd, 2, 62, 90, false, 0xb8b9_34c7_8e8f_daad),
    ("jpxdecode", 0x7005, 3, 205, 141, false, 0x5e43_1046_04f5_4a2d),
    ("bug_1258968", 0x5, 1, 540, 720, false, 0x1cef_0272_135e_3a1a),
    ("bug_1258968", 0xd, 2, 504, 378, false, 0x6646_8c3e_43ad_f20a),
    ("bug_1258968", 0x7005, 3, 675, 900, false, 0x6556_deb7_0a0e_dd27),
    ("random_1", 0x5, 1, 200, 200, false, 0x021a_ea7f_7e35_c81e),
    ("random_1", 0xd, 2, 140, 140, false, 0x06ac_abf9_ce58_9c21),
    ("random_1", 0x7005, 3, 320, 320, false, 0x89b2_8ff8_b400_6785),
    ("random_2", 0x5, 1, 200, 200, false, 0x4fe6_4ca7_028b_09f0),
    ("random_2", 0xd, 2, 140, 140, false, 0x73a2_d9e6_1882_1d6a),
    ("random_2", 0x7005, 3, 320, 320, false, 0x0824_d7cb_cafc_16dd),
    ("random_3", 0x5, 1, 150, 120, false, 0x2916_876f_179c_2309),
    ("random_3", 0xd, 2, 84, 105, false, 0xcdbf_b976_7894_136d),
    ("random_3", 0x7005, 3, 240, 192, false, 0x7723_2fef_c538_2b98),
    ("pattern_stroke_uncolored", 0x5, 0, 300, 450, true, 0x2d96_15f7_fc7e_d5bd),
    ("pattern_stroke_uncolored", 0x25, 0, 200, 300, true, 0x540b_434c_ca36_47c5),
    ("alpha_composite", 0x5, 0, 675, 900, true, 0x63a2_fc6b_1899_3b37),
    ("alpha_composite", 0x25, 0, 450, 600, true, 0x1213_0cd3_458d_fbd5),
    ("random_1", 0x5, 0, 300, 300, true, 0x44b0_75c2_677f_9401),
    ("random_1", 0x25, 0, 200, 200, true, 0x24cd_deb7_e8cd_6109),
    ("random_2", 0x5, 0, 300, 300, true, 0x12f7_f970_c0dc_dee5),
    ("random_2", 0x25, 0, 200, 200, true, 0x044e_5733_f568_d245),
];

fn load(data: Vec<u8>) -> (Rc<Document>, Page) {
    let doc = Document::new(Some(DocRenderData::new()), Some(DocPageData::new()));
    doc.load_doc(Rc::new(ReadOnlySpanStream::new(data)), &ByteString::new())
        .expect("the document loads");
    let mut page = Page::load(&doc, 0).expect("the first page loads");
    page.parse_content();
    (doc, page)
}

fn open(name: &str) -> (Rc<Document>, Page) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/resources");
    load(std::fs::read(path.join(format!("{name}.pdf"))).expect(name))
}

fn new_bitmap(width: i32, height: i32, background: u32) -> Rc<RefCell<DIBitmap>> {
    let mut bitmap = DIBitmap::with_size(width, height, DibFormat::Bgrx).expect("a bitmap");
    bitmap.clear(background);
    Rc::new(RefCell::new(bitmap))
}

fn checksum(bitmap: &DIBitmap) -> u64 {
    let width = bitmap.width() as usize * 4;
    (0..bitmap.height())
        .flat_map(|row| bitmap.scanline(row)[..width].as_chunks::<4>().0)
        .flat_map(|pixel| &pixel[..3])
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
        })
}

fn render(
    page: &Page,
    flags: u32,
    rotate: i32,
    (width, height): (i32, i32),
    background: u32,
    color_scheme: Option<ColorScheme>,
) -> u64 {
    let bitmap = new_bitmap(width, height, background);
    let options = PageRenderOptions {
        flags,
        color_scheme,
        cancel: None,
    };
    let progress = render_page_bitmap(page, &bitmap, 0, 0, width, height, rotate, &options);
    assert_eq!(progress, RenderProgress::Done);
    let bitmap = bitmap.borrow();
    checksum(&bitmap)
}

fn color_scheme(colors: [u32; 4]) -> ColorScheme {
    let [
        path_fill_color,
        path_stroke_color,
        text_fill_color,
        text_stroke_color,
    ] = colors;
    ColorScheme {
        path_fill_color,
        path_stroke_color,
        text_fill_color,
        text_stroke_color,
    }
}

#[test]
fn pages_are_those_of_pdfium() {
    let mut wrong = String::new();
    for &(name, flags, rotate, width, height, forced, expected) in PAGES {
        let (_doc, page) = open(name);
        let scheme = forced.then(|| color_scheme([BLUE, GREEN, RED, PINK]));
        let found = render(&page, flags, rotate, (width, height), WHITE, scheme);
        if found != expected {
            let _ = writeln!(
                wrong,
                "{name} {flags:#x} {rotate} {width}x{height} {forced}: {found:#x}"
            );
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn zero_tiling_pattern_step509964646() {
    // Rendering a tiling pattern with a zero step should not hang.
    let (_doc, page) = open("bug_509964646");
    let found = render(&page, NO_NATIVETEXT, 0, (300, 300), WHITE, None);
    assert_eq!(found, 0x518c_db74_acde_fe35);
}

#[test]
fn image_pattern_color_space() {
    // Rendering an image with a Pattern color space should not crash.
    let (_doc, page) = open("image_pattern_colorspace");
    let found = render(&page, NO_NATIVETEXT, 0, (100, 100), WHITE, None);
    assert_eq!(found, 0x4d48_4a71_c161_35b5);
}

#[test]
fn render_without_pause() {
    let (_doc, page) = open("annotation_stamp_with_ap");
    let found = render(&page, NO_NATIVETEXT, 0, (595, 842), WHITE, None);
    assert_eq!(found, 0xf3c2_a5a5_3013_dca0);
}

#[test]
fn render_text_with_color_scheme() {
    let (_doc, page) = open("hello_world");
    let scheme = color_scheme([BLACK, WHITE, WHITE, WHITE]);
    let found = render(&page, NO_NATIVETEXT, 0, (200, 200), BLACK, Some(scheme));
    assert_eq!(found, 0x1228_7c0b_0abb_766f);
}

#[test]
fn render_path_with_color_scheme() {
    let (_doc, page) = open("rectangles");
    let scheme = color_scheme([WHITE, RED, BLUE, BLUE]);
    let found = render(&page, NO_NATIVETEXT, 0, (200, 300), BLACK, Some(scheme));
    assert_eq!(found, 0x8291_27a4_07ec_9ce5);
}

#[test]
fn render_path_with_color_scheme_and_convert_fill_to_stroke() {
    let (_doc, page) = open("rectangles");
    let scheme = color_scheme([WHITE, RED, BLUE, BLUE]);
    let flags = NO_NATIVETEXT | render_flags::CONVERT_FILL_TO_STROKE;
    let found = render(&page, flags, 0, (200, 300), BLACK, Some(scheme));
    assert_eq!(found, 0xd171_077b_a909_8325);
}

#[test]
fn render_path_object_usability() {
    const ALL_RECTANGLES_USED: u64 = 0x44f8_9784_c7ce_bee5;
    const ONE_RECTANGLE_INACTIVE: u64 = 0x3475_70e4_0f19_bfd5;

    let (_doc, mut page) = open("rectangles");
    let draw = |page: &Page| render(page, NO_NATIVETEXT, 0, (200, 300), WHITE, None);
    assert_eq!(draw(&page), ALL_RECTANGLES_USED);

    assert_eq!(page.get_page_object_count(), 8);
    let set_is_active = |page: &mut Page, active| {
        Rc::get_mut(&mut page.page_objects_mut()[4])
            .expect("nobody else has the object")
            .set_is_active(active);
    };
    set_is_active(&mut page, false);
    assert_eq!(draw(&page), ONE_RECTANGLE_INACTIVE);
    set_is_active(&mut page, true);
    assert_eq!(draw(&page), ALL_RECTANGLES_USED);
}

#[test]
fn render_highlight_with_color_scheme() {
    // The fill color rendered for highlight is different from the normal path
    // since highlights have Multiply blend mode.
    let (_doc, page) = open("annotation_highlight_square_with_ap");
    let scheme = color_scheme([RED, GREEN, WHITE, WHITE]);
    let found = render(&page, ANNOT, 0, (612, 792), BLUE, Some(scheme));
    assert_eq!(found, 0xc284_f122_e283_b7b3);
}

#[test]
fn render_highlight_with_color_scheme_and_convert_fill_to_stroke() {
    let (_doc, page) = open("annotation_highlight_square_with_ap");
    let scheme = color_scheme([RED, GREEN, WHITE, WHITE]);
    let flags = ANNOT | render_flags::CONVERT_FILL_TO_STROKE;
    let found = render(&page, flags, 0, (612, 792), BLUE, Some(scheme));
    assert_eq!(found, 0xf395_1780_8c45_2437);
}

#[test]
fn render_stamp_with_color_scheme() {
    let (_doc, page) = open("annotation_stamp_with_ap");
    let scheme = color_scheme([BLUE, GREEN, RED, RED]);
    let found = render(&page, ANNOT, 0, (595, 842), WHITE, Some(scheme));
    assert_eq!(found, 0xec99_af95_47f1_fab5);
}

#[test]
fn cancelling_stops_between_objects() {
    let (_doc, page) = open("rectangles");
    let blank = checksum(&new_bitmap(200, 300, WHITE).borrow());

    // Stopped before the first object.
    let bitmap = new_bitmap(200, 300, WHITE);
    let options = PageRenderOptions {
        flags: NO_NATIVETEXT,
        color_scheme: None,
        cancel: Some(&|| true),
    };
    let progress = render_page_bitmap(&page, &bitmap, 0, 0, 200, 300, 0, &options);
    assert_eq!(progress, RenderProgress::Stopped);
    assert_eq!(checksum(&bitmap.borrow()), blank);

    // Stopped on the way: something is there, but not everything.
    let bitmap = new_bitmap(200, 300, WHITE);
    let asked = Cell::new(0);
    let cancel = || {
        asked.set(asked.get() + 1);
        asked.get() > 3
    };
    let options = PageRenderOptions {
        cancel: Some(&cancel),
        ..options
    };
    let progress = render_page_bitmap(&page, &bitmap, 0, 0, 200, 300, 0, &options);
    assert_eq!(progress, RenderProgress::Stopped);
    let part = checksum(&bitmap.borrow());
    assert_ne!(part, blank);
    assert_ne!(part, 0x44f8_9784_c7ce_bee5);
}

/// A document of a page of 200 by 200 with these resources and this content;
/// the objects given come after it, from number 5 on.
fn document(resources: &str, content: &str, objects: &[String]) -> Vec<u8> {
    let mut all = vec![
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Count 1/Kids[3 0 R]>>".to_string(),
        format!(
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Contents 4 0 R/Resources<<{resources}>>>>"
        ),
        stream("", content),
    ];
    all.extend_from_slice(objects);

    let mut pdf = "%PDF-1.7\n".to_string();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", all.len() + 1);
    for (index, object) in all.iter().enumerate() {
        let _ = writeln!(table, "{:010} 00000 n ", pdf.len());
        let _ = write!(pdf, "{} 0 obj\n{object}\nendobj\n", index + 1);
    }
    let start = pdf.len();
    let _ = write!(
        pdf,
        "{table}trailer<</Size {}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n",
        all.len() + 1
    );
    pdf.into_bytes()
}

fn stream(dict: &str, data: &str) -> String {
    format!("<<{dict}/Length {}>>stream\n{data}\nendstream", data.len())
}

/// Draws a page that means harm: on a thread with a stack of 2 MiB, as those
/// of the standard library have, and within some seconds also when not
/// optimized.
fn survives(name: &str, pdf: Vec<u8>) -> RenderProgress {
    let start = Instant::now();
    let progress = std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            let (_doc, page) = load(pdf);
            let bitmap = new_bitmap(200, 200, WHITE);
            let cancel = || start.elapsed() > Duration::from_secs(60);
            let options = PageRenderOptions {
                flags: ANNOT,
                color_scheme: None,
                cancel: Some(&cancel),
            };
            render_page_bitmap(&page, &bitmap, 0, 0, 200, 200, 0, &options)
        })
        .expect("a thread")
        .join()
        .unwrap_or_else(|_| panic!("{name} panics"));
    assert!(start.elapsed() < Duration::from_secs(60), "{name} hangs");
    progress
}

#[test]
fn forms_masks_patterns_and_glyphs_that_use_themselves() {
    let form = |resources: &str, content: &str| {
        stream(
            &format!(
                "/Type/XObject/Subtype/Form/BBox[0 0 200 200]/Group<</S/Transparency>>/Resources<<{resources}>>"
            ),
            content,
        )
    };
    survives(
        "a form",
        document(
            "/XObject<</F 5 0 R>>",
            "/F Do",
            &[form("/XObject<</F 5 0 R>>", "0 0 9 9 re f /F Do /F Do")],
        ),
    );
    survives(
        "a soft mask",
        document(
            "/ExtGState<</G 6 0 R>>",
            "/G gs 0 0 200 200 re f",
            &[
                form("/ExtGState<</G 6 0 R>>", "/G gs 1 g 0 0 90 90 re f"),
                "<</SMask<</S/Luminosity/G 5 0 R>>>>".to_string(),
            ],
        ),
    );
    survives(
        "a tiling pattern",
        document(
            "/Pattern<</P 5 0 R>>",
            "/Pattern cs /P scn 0 0 200 200 re f",
            &[stream(
                "/PatternType 1/PaintType 1/TilingType 1/BBox[0 0 20 20]/XStep 20/YStep 20/Resources<</Pattern<</P 5 0 R>>>>",
                "/Pattern cs /P scn 0 0 15 15 re f",
            )],
        ),
    );
    survives(
        "a type 3 glyph",
        document(
            "/Font<</F 5 0 R>>",
            "BT /F 30 Tf 9 9 Td (aaa) Tj ET",
            &[
                "<</Type/Font/Subtype/Type3/FontBBox[0 0 1 1]/FontMatrix[1 0 0 1 0 0]/CharProcs<</a 6 0 R>>/Encoding<</Differences[97/a]>>/FirstChar 97/LastChar 97/Widths[1]/Resources<</Font<</F 5 0 R>>>>>>".to_string(),
                stream("", "1 0 d0 0 0 1 1 re f BT /F 1 Tf (aa) Tj ET"),
            ],
        ),
    );
}

#[test]
fn deeply_nested_forms() {
    let forms: Vec<String> = (0..200)
        .map(|i| {
            stream(
                &format!(
                    "/Type/XObject/Subtype/Form/BBox[0 0 200 200]/Group<</S/Transparency/I true>>/Resources<</XObject<</F {} 0 R>>/ExtGState<</G<</ca .5/BM/Multiply>>>>>>",
                    i + 6
                ),
                "/G gs 0 0 200 200 re f /F Do",
            )
        })
        .collect();
    survives(
        "nested forms",
        document("/XObject<</F 5 0 R>>", "/F Do", &forms),
    );
}

#[test]
fn tiling_patterns_with_tiny_steps() {
    for (step, matrix) in [
        ("0.0001", "1 0 0 1 0 0"),
        ("-0.0001", "1 0 0 1 0 0"),
        ("1e-30", "1 0 0 1 0 0"),
        ("1", "0.00001 0 0 0.00001 0 0"),
        ("1", "1 1 1 1 0 0"),
        ("1", "1e30 0 0 1e30 0 0"),
        ("99999999999", "1 0 0 1 0 0"),
    ] {
        let pattern = stream(
            &format!(
                "/PatternType 1/PaintType 1/TilingType 1/BBox[0 0 50 50]/XStep {step}/YStep {step}/Matrix[{matrix}]/Resources<<>>"
            ),
            "1 0 0 rg 0 0 25 25 re f",
        );
        let pdf = document(
            "/Pattern<</P 5 0 R>>",
            "/Pattern cs /P scn 0 0 200 200 re f",
            &[pattern],
        );
        survives(&format!("step {step} of {matrix}"), pdf);
    }
}

#[test]
fn shadings_with_wild_numbers() {
    let function =
        "/Function<</FunctionType 2/Domain[0 1]/C0[1 0 0]/C1[0 0 1]/N 1>>/Extend[true true]";
    for (kind, rest) in [
        (2, "/Coords[0 0 1e38 -1e38]"),
        (2, "/Coords[5 5 5 5]"),
        (3, "/Coords[0 0 1e38 100 100 0]"),
        (3, "/Coords[100 100 -5 100 100 1e-30]"),
        (3, "/Coords[0 0 0 0 0 0]"),
        (1, "/Matrix[0 0 0 0 0 0]"),
        (1, "/Matrix[1e38 1e38 1e38 1e38 1e38 1e38]"),
    ] {
        let shading = format!("<</ShadingType {kind}/ColorSpace/DeviceRGB{rest}{function}>>");
        let pdf = document("/Shading<</S 5 0 R>>", "/S sh", &[shading]);
        survives(&format!("shading {kind} with {rest}"), pdf);
    }

    // Meshes of 100 patches or triangles far outside of the page.
    for kind in 4..=7 {
        for decode in ["-1e38 1e38", "0 1e9", "100 100", "-32768 32767"] {
            let dict = format!(
                "/ShadingType {kind}/ColorSpace/DeviceRGB/BitsPerCoordinate 8/BitsPerComponent 8/BitsPerFlag 8/VerticesPerRow 2/Decode[{decode} {decode} 0 1 0 1 0 1]"
            );
            let data = "\0".repeat(37)
                + &(0..3700_u32)
                    .map(|i| char::from((i * i * 31 % 127) as u8))
                    .collect::<String>();
            let pdf = document("/Shading<</S 5 0 R>>", "/S sh", &[stream(&dict, &data)]);
            survives(&format!("mesh {kind} with {decode}"), pdf);
        }
    }
}

fn is_stopped_with(max_work: u64, page: &Page) -> bool {
    let control = RenderControl::with_max_work(None, max_work);
    let context = RenderContext::for_page(page, &control);
    let bitmap = new_bitmap(200, 300, WHITE);
    let mut device = RenderDevice::create_for_bitmap(bitmap, None, false).expect("a device");
    let mut status = RenderStatus::new(&context, &mut device);
    status.initialize(None, None);
    status.render_object_list(page, &page.get_display_matrix());
    status.is_stopped()
}

#[test]
fn a_page_with_more_work_than_allowed_is_stopped() {
    let (_doc, page) = open("rectangles");
    assert!(is_stopped_with(2500, &page));
    assert!(!is_stopped_with(1 << 24, &page));

    // The mask is the content of the page, and each object of the form has
    // the mask too, so that the work grows with the power of the depth.
    let (_doc, page) = load(document(
        "/ExtGState<</G<</SMask<</S/Alpha/G 4 0 R>>>>>>/XObject<</F 5 0 R>>",
        "/G gs /F Do",
        &[stream(
            "/Type/XObject/Subtype/Form/BBox[0 0 200 200]",
            "0 0 50 100 re f 50 0 100 100 re f",
        )],
    ));
    assert!(is_stopped_with(1 << 26, &page));
}

// Ported from PDFium: core/fpdfdoc/cpdf_annotlist_unittest.cpp
//
// The pop-up of a comment is not drawn while it is closed. It is given its
// appearance when it is drawn first, and keeps it.
#[test]
fn cpdf_popup_render_test_popup_rendering() {
    for use_render_context in [false, true] {
        let document = Document::new(Some(DocRenderData::new()), Some(DocPageData::new()));
        document.set_root_for_testing(Some(Dictionary::new()));
        let page_dict = Dictionary::new();
        let annotation = Dictionary::new();
        annotation.set_for("Subtype", Name::new("Text"));
        annotation.set_for("Contents", PdfString::new("Regression comment".into()));
        let annots = Array::new();
        annots.append(&annotation);
        page_dict.set_for("Annots", annots);
        let page = Page::new(&document, Rc::clone(&page_dict)).unwrap();

        let list = AnnotList::new(&document, &page_dict, page.get_page_width());
        assert_eq!(list.count(), 2);
        let popup = list.get_at(1).unwrap();
        assert_eq!(popup.get_subtype(), AnnotSubtype::Popup);
        assert!(!popup.get_annot_dict().key_exist("AP"));

        // Whether something is drawn, and the blue, green and red in the
        // middle.
        let draw_popup = || {
            let bitmap = new_bitmap(256, 256, WHITE);
            let mut device =
                RenderDevice::create_for_bitmap(Rc::clone(&bitmap), None, false).unwrap();
            let (matrix, mode) = (Matrix::IDENTITY, AppearanceMode::Normal);
            let result = if use_render_context {
                let control = RenderControl::default();
                let mut context = RenderContext::for_page(&page, &control);
                let result = draw_in_context(popup, &page, &mut context, &matrix, mode);
                context.render(&mut device, None, None);
                result
            } else {
                draw_appearance(popup, &page, &mut device, &matrix, mode)
            };
            let middle = bitmap.borrow().scanline(128)[128 * 4..][..3].to_vec();
            (result, middle)
        };

        assert_eq!(draw_popup(), (false, vec![0xff; 3]));
        popup.set_open_state(true);
        assert_eq!(draw_popup(), (true, vec![0, 0xff, 0xff]));
        assert!(popup.get_annot_dict().key_exist("AP"));

        let object_count = document.get_last_obj_num();
        popup.set_open_state(false);
        assert_eq!(draw_popup(), (false, vec![0xff; 3]));
        popup.set_open_state(true);
        assert_eq!(draw_popup(), (true, vec![0, 0xff, 0xff]));
        assert_eq!(document.get_last_obj_num(), object_count);
    }
}
