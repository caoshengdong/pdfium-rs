// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fpdfapi/page/cpdf_streamcontentparser_unittest.cpp

use super::*;
use crate::test_support::{dict, int, name, name_array, nums, stream, stream_ref, test_document};

#[test]
fn pdf_find_key_abbreviation() {
    let find = |abbr: &str| find_full_name(&INLINE_KEY_ABBR, abbr.as_bytes());
    assert_eq!(find("BPC"), Some("BitsPerComponent"));
    assert_eq!(find("W"), Some("Width"));
    assert_eq!(find(""), None);
    assert_eq!(find("NoInList"), None);
    // Prefix should not match.
    assert_eq!(find("WW"), None);
}

#[test]
fn pdf_find_value_abbreviation() {
    let find = |abbr: &str| find_full_name(&INLINE_VALUE_ABBR, abbr.as_bytes());
    assert_eq!(find("G"), Some("DeviceGray"));
    assert_eq!(find("DCT"), Some("DCTDecode"));
    assert_eq!(find(""), None);
    assert_eq!(find("NoInList"), None);
    // Prefix should not match.
    assert_eq!(find("II"), None);
}

/// What a content stream makes, and how much of it was read.
fn parse(
    doc: &Rc<Document>,
    contents: &[u8],
    resources: Option<Rc<Dictionary>>,
) -> (PageObjectHolder, usize) {
    let mut holder = PageObjectHolder::new(doc, dict(vec![]), None, None);
    let mut recursion_state = RecursionState::default();
    let mut parser = StreamContentParser::new(
        Rc::clone(doc),
        None,
        None,
        None,
        &mut holder,
        resources,
        &FloatRect::default(),
        None,
        &mut recursion_state,
    );
    let parsed = parser.parse(contents, 0, 0, &Rc::from([0]));
    (holder, parsed)
}

#[test]
fn paths_do_not_keep_points_of_previous_paths() {
    for (previous_path, expected_object_count, is_clip) in [
        // Drawn.
        ("0 0 m 1 0 l 2 0 l S", 2, false),
        // Ended without painting or clipping.
        ("0 0 10 10 re n", 1, false),
        // Closed single point, butt line cap: not drawn.
        ("5 5 m h S", 1, false),
        // Closed single point used as a clip.
        ("6 6 m h W n", 1, true),
    ] {
        let contents = format!("{previous_path} 9 9 m 8 8 l S\n");
        let doc = test_document();
        let (holder, parsed) = parse(&doc, contents.as_bytes(), None);
        assert_eq!(contents.len(), parsed);
        assert_eq!(expected_object_count, holder.get_page_object_count());

        // The last path must only have its own points. The path before it may
        // only leave a clip behind.
        let path_obj = holder.page_objects().last().unwrap().as_path().unwrap();
        let points = path_obj.path().get_points();
        assert_eq!(2, points.len());
        assert_eq!(PointF::new(9.0, 9.0), points[0].point);
        assert_eq!(PointF::new(8.0, 8.0), points[1].point);
        assert_eq!(is_clip, path_obj.clip_path().has_ref());
    }
}

#[test]
fn large_path_followed_by_another_path() {
    // Exceeds MAX_RETAINED_PATH_POINTS (256) so the parser frees the path
    // point buffer before parsing the next path.
    const LARGE_PATH_LINE_COUNT: usize = 256;
    let contents = format!(
        "0 0 m {}S 9 9 m 8 8 l S\n",
        "1 0 l ".repeat(LARGE_PATH_LINE_COUNT)
    );

    let doc = test_document();
    let (holder, parsed) = parse(&doc, contents.as_bytes(), None);
    assert_eq!(contents.len(), parsed);
    assert_eq!(2, holder.get_page_object_count());

    let points = |i: usize| {
        holder.page_objects()[i]
            .as_path()
            .unwrap()
            .path()
            .get_points()
            .to_vec()
    };
    assert_eq!(LARGE_PATH_LINE_COUNT + 1, points(0).len());
    let next = points(1);
    assert_eq!(2, next.len());
    assert_eq!(PointF::new(9.0, 9.0), next[0].point);
    assert_eq!(PointF::new(8.0, 8.0), next[1].point);
}

// PDFium has no unit test for what follows.

#[test]
fn operands() {
    let doc = test_document();
    // Operands that are missing are 0, and those that are too many do not
    // matter.
    let (holder, _) = parse(&doc, b"1 2 3 4 5 6 re f 7 w 9 re S", None);
    let path = |i: usize| holder.page_objects()[i].as_path().unwrap();
    assert_eq!(
        path(0).path().get_points()[2].point,
        PointF::new(3.0 + 5.0, 4.0 + 6.0)
    );
    assert_eq!(path(1).path().get_points()[1].point, PointF::new(0.0, 0.0));
    assert_eq!(path(1).graph_state().line_width(), 7.0);

    // More than 16 operands: the new ones are not put at the end, so that the
    // last operand is an older one.
    let contents = format!("{}5 w 0 0 m 1 1 l S", "1 ".repeat(40));
    let (holder, _) = parse(&doc, contents.as_bytes(), None);
    let path = holder.page_objects()[0].as_path().unwrap();
    assert_eq!(path.graph_state().line_width(), 1.0);
}

#[test]
fn states() {
    let doc = test_document();
    let contents = b"q 2 0 0 2 10 10 cm 1 0 0 rg 3 w 1 J 2 j [1 2] 3 d 0 0 5 5 re B Q \
        Q Q 0 0 5 5 re f*";
    let (holder, _) = parse(&doc, contents, None);
    let [first, second] = holder.page_objects() else {
        panic!("two objects");
    };
    let (first, second) = (first.as_path().unwrap(), second.as_path().unwrap());
    assert!(first.stroke());
    assert_eq!(first.filltype(), FillType::Winding);
    assert_eq!(*first.matrix(), Matrix::new(2.0, 0.0, 0.0, 2.0, 10.0, 10.0));
    assert_eq!(first.graph_state().line_width(), 3.0);
    assert_eq!(first.graph_state().line_cap(), LineCap::Round);
    assert_eq!(first.graph_state().line_dash_array(), [1.0, 2.0]);
    // The box has the line width, and what mitered corners may take.
    assert_eq!(*first.get_rect(), FloatRect::new(4.0, 4.0, 26.0, 26.0));
    assert!(!second.stroke());
    assert_eq!(second.filltype(), FillType::EvenOdd);
    assert_eq!(*second.matrix(), Matrix::IDENTITY);
    assert_eq!(second.graph_state().line_width(), 1.0);
    assert_eq!(*second.get_rect(), FloatRect::new(0.0, 0.0, 5.0, 5.0));
}

#[test]
fn marks() {
    let doc = test_document();
    let resources = dict(vec![(
        "Properties",
        dict(vec![("P1", dict(vec![("MCID", int(7))]).into())]).into(),
    )]);
    let contents = b"EMC /A BMC 0 0 1 1 re f /B <</MCID 3>> BDC 0 0 1 1 re f EMC \
        0 0 1 1 re f EMC /C /P1 BDC 0 0 1 1 re f EMC /D /P2 BDC 0 0 1 1 re f";
    let (holder, _) = parse(&doc, contents, Some(resources));
    let marks: Vec<_> = holder
        .page_objects()
        .iter()
        .map(|object| {
            let marks = object.get_content_marks();
            let names: Vec<_> = (0..marks.count_items())
                .map(|i| marks.get_item(i).unwrap().get_name().to_string())
                .collect();
            (names.join(" "), marks.get_marked_content_id())
        })
        .collect();
    let expected = [("A", -1), ("A B", 3), ("A", -1), ("C", 7), ("", -1)];
    assert_eq!(marks, expected.map(|(names, id)| (names.to_string(), id)));
}

#[test]
fn text() {
    let doc = test_document();
    let font = dict(vec![
        ("Type", name("Font")),
        ("Subtype", name("Type1")),
        ("BaseFont", name("Helvetica")),
        ("FirstChar", int(0)),
        ("Widths", nums(&[500.0; 256])),
    ]);
    let resources = dict(vec![("Font", dict(vec![("F1", font.into())]).into())]);
    let contents = b"BT /F1 10 Tf 12 TL 100 200 Td (ab) Tj [200 (c) -100 (d) 100] TJ (e) ' \
        2 0 0 2 0 0 Tm 5 Ts (f) Tj 50 Tz 1 2 (g) \" [()(x) 1000] TJ (y) Tj /None 7 Tf (z) Tj ET";
    let (holder, _) = parse(&doc, contents, Some(resources));
    let texts: Vec<_> = holder
        .page_objects()
        .iter()
        .map(|object| object.as_text().unwrap())
        .collect();
    let positions: Vec<_> = texts
        .iter()
        .map(|text| (text.get_pos().x, text.get_pos().y, text.char_count()))
        .collect();
    assert_eq!(
        positions,
        [
            (100.0, 200.0, 2),
            // After ten units, and two back.
            (108.0, 200.0, 2),
            (100.0, 188.0, 1),
            (0.0, 10.0, 1),
            // The new line is under the first one: 12 units of twice the size.
            (0.0, -14.0, 1),
            // Half as wide, with the character space, which is not scaled in
            // the text matrix that this is under.
            (7.0, -14.0, 1),
            // The kerning after an empty string is not applied.
            (14.0, -14.0, 1),
            (21.0, -14.0, 1),
        ]
    );
    assert_eq!(texts[0].get_resource_name(), "F1");
    assert_eq!(texts[0].get_font_size(), 10.0);
    // Helvetica for a font that is missing.
    assert_eq!(
        *texts[7].get_font().unwrap().get_base_font_name(),
        "Helvetica"
    );
    assert_eq!(texts[7].get_font_size(), 7.0);
}

#[test]
fn text_clip() {
    let doc = test_document();
    let contents = b"BT /F 10 Tf 7 Tr (ab) Tj (c) Tj ET 0 0 1 1 re f BT 0 Tr (d) Tj ET";
    let (holder, _) = parse(&doc, contents, None);
    let clips: Vec<_> = holder
        .page_objects()
        .iter()
        .map(|object| object.clip_path().get_text_count())
        .collect();
    // The two texts, and a separator after them.
    assert_eq!(clips, [0, 0, 3, 3]);
    let clip = holder.page_objects()[2].clip_path();
    assert_eq!(clip.get_text(0).unwrap().char_count(), 2);
    assert!(clip.get_text(2).is_none());
}

#[test]
fn nested_forms() {
    let doc = test_document();
    // A form that shows itself.
    let resources = dict(vec![]);
    let form = stream(
        b"/Fm Do 0 0 1 1 re f",
        vec![
            ("Subtype", name("Form")),
            ("Resources", resources.clone().into()),
        ],
    );
    let objnum = doc.add_indirect_object(form);
    let reference = Reference::new(Some(doc.holder()), objnum);
    resources.set_for("XObject", dict(vec![("Fm", reference.into())]));

    let (holder, _) = parse(&doc, b"2 0 0 2 0 0 cm /Fm Do", Some(resources));
    let form = holder.page_objects()[0].as_form().unwrap();
    assert_eq!(
        *form.form_matrix(),
        Matrix::new(2.0, 0.0, 0.0, 2.0, 0.0, 0.0)
    );
    assert_eq!(form.get_resource_name(), "Fm");
    let objects = form.form().page_objects();
    assert_eq!(objects.len(), 2);
    // The data is not compressed, so that it is known to be the same.
    assert_eq!(
        objects[0].as_form().unwrap().form().get_page_object_count(),
        0
    );
    assert!(objects[1].is_path());
}

#[test]
fn many_nested_forms() {
    let doc = test_document();
    // Each form shows the next one ten times.
    let mut next = stream_ref(&doc, b"0 0 1 1 re f", vec![("Subtype", name("Form"))]);
    for _ in 0..12 {
        let resources = dict(vec![("XObject", dict(vec![("F", next)]).into())]);
        next = stream_ref(
            &doc,
            &b"/F Do ".repeat(10),
            vec![("Subtype", name("Form")), ("Resources", resources.into())],
        );
    }
    let resources = dict(vec![("XObject", dict(vec![("F", next)]).into())]);
    let (holder, _) = parse(&doc, b"/F Do", Some(resources));
    assert_eq!(holder.get_page_object_count(), 1);
}

#[test]
fn deep_forms_and_long_lists() {
    let doc = test_document();
    // Each form shows the next one.
    let mut next = stream_ref(&doc, b"0 0 1 1 re f", vec![("Subtype", name("Form"))]);
    for _ in 0..100 {
        let resources = dict(vec![("XObject", dict(vec![("F", next)]).into())]);
        let entries = vec![("Subtype", name("Form")), ("Resources", resources.into())];
        next = stream_ref(&doc, b"/F Do", entries);
    }
    let resources = dict(vec![("XObject", dict(vec![("F", next)]).into())]);
    let (holder, _) = parse(&doc, b"/F Do", Some(resources));
    let mut object = Rc::clone(&holder.page_objects()[0]);
    let mut depth = 0;
    while let Some(form) = object.as_form() {
        depth += 1;
        let Some(next) = form.form().page_objects().first().cloned() else {
            break;
        };
        object = next;
    }
    // The page is one of the 41 levels; the form after them is empty.
    assert_eq!(depth, MAX_FORM_LEVEL + 1);
    drop((holder, object));

    // States and marks that are never taken off.
    let contents = b"q /A BMC 0 0 1 1 re W n 0 0 1 1 re f\n".repeat(20_000);
    let (holder, _) = parse(&doc, &contents, None);
    assert_eq!(holder.get_page_object_count(), 20_000);
    let last = holder.page_objects().last().unwrap();
    assert_eq!(last.get_content_marks().count_items(), 20_000);
}

/// Ported from testing/resources/drawing/default_colorspace_initial_color.in:
/// `cs` with a device colour space that a default colour space replaces
/// gives the initial colour of the device colour space
/// (crbug.com/572287932).
#[test]
fn default_colorspace_initial_color() {
    let doc = test_document();
    let ink = dict(vec![
        ("FunctionType", int(2)),
        ("Domain", nums(&[0.0, 1.0])),
        ("C0", nums(&[0.0, 0.0, 1.0])),
        ("C1", nums(&[1.0, 1.0, 0.0])),
        ("N", int(1)),
    ]);
    let calculator = |code: &[u8], inputs: usize| {
        let entries = vec![
            ("FunctionType", int(4)),
            ("Domain", nums(&[0.0, 1.0].repeat(inputs))),
            ("Range", nums(&[0.0, 1.0].repeat(3))),
        ];
        stream_ref(&doc, code, entries)
    };
    let color_space = |family: &str, names: Object, function: Object| {
        let array = name_array(&[family]);
        array.append(names);
        array.append(Name::new("DeviceRGB"));
        array.append(function);
        Object::from(array)
    };
    let color_spaces = dict(vec![
        (
            "DefaultGray",
            color_space("Separation", name("Ink"), ink.into()),
        ),
        (
            "DefaultRGB",
            color_space(
                "DeviceN",
                name_array(&["InkA", "InkB", "InkC"]).into(),
                calculator(b"{ pop pop 0.5 0 }", 3),
            ),
        ),
        (
            "DefaultCMYK",
            color_space(
                "DeviceN",
                name_array(&["InkA", "InkB", "InkC", "InkD"]).into(),
                calculator(b"{ 4 1 roll pop pop exch 0 }", 4),
            ),
        ),
    ]);
    let resources = dict(vec![("ColorSpace", color_spaces.into())]);
    let contents = b"q 1 0 0 rg /DeviceGray cs 10 60 40 40 re f Q
        q 1 0 0 rg /DeviceRGB cs 60 60 40 40 re f Q
        q 1 0 0 rg /DeviceCMYK cs 110 60 40 40 re f Q
        q 1 0 0 RG /DeviceGray CS 10 30 m 50 30 l S Q
        q 1 0 0 RG /DeviceRGB CS 60 30 m 100 30 l S Q
        q 1 0 0 RG /DeviceCMYK CS 110 30 m 150 30 l S Q";
    let (holder, _) = parse(&doc, contents, Some(resources));
    let state = |i: usize| holder.page_objects()[i].color_state();
    // Blue, dark green and green, as 0x00BBGGRR.
    let expected = [0xff_00_00, 0x00_80_00, 0x00_ff_00];
    assert_eq!([0, 1, 2].map(|i| state(i).get_fill_color_ref()), expected);
    assert_eq!([3, 4, 5].map(|i| state(i).get_stroke_color_ref()), expected);
}

#[test]
fn inline_images() {
    let doc = test_document();
    let contents = b"q 8 0 0 2 0 0 cm BI /W 8 /H 2 /IM true ID ab EI Q \
        BI /W 1 /H 1 /BPC 8 /CS /RGB /F /AHx ID 010203> EI \
        BI /W 1 Tj /H 1 ID x EI 0 0 1 1 re f";
    let (holder, _) = parse(&doc, contents, None);
    let image = |i: usize| holder.page_objects()[i].as_image().unwrap();
    assert_eq!(
        *image(0).matrix(),
        Matrix::new(8.0, 0.0, 0.0, 2.0, 0.0, 0.0)
    );
    let mask = image(0).get_image().unwrap();
    assert!(mask.is_mask());
    assert_eq!(mask.get_stream().get_raw_size(), 2);
    assert_eq!(
        holder.get_mask_bounding_boxes(),
        [FloatRect::new(0.0, 0.0, 8.0, 2.0)]
    );
    let rgb = image(1).get_image().unwrap();
    let rgb_dict = rgb.get_stream().get_dict();
    assert_eq!(rgb_dict.get_byte_string_for("Filter"), "ASCIIHexDecode");
    assert_eq!(rgb_dict.get_byte_string_for("ColorSpace"), "DeviceRGB");
    assert_eq!(rgb_dict.get_integer_for("BitsPerComponent"), 8);
    // The third is not an image.
    assert!(holder.page_objects().last().unwrap().is_path());
}

#[test]
fn colors() {
    let doc = test_document();
    let resources = dict(vec![(
        "ColorSpace",
        dict(vec![("DefaultCMYK", name_array(&["DeviceCMYK"]).into())]).into(),
    )]);
    let contents = b"0.5 g 1 0 0 RG 0 0 1 1 re B /DeviceCMYK cs 0 0 1 1 re f \
        0 1 1 0 k 0 0 1 1 re f 1 2 k /None cs 0 0 1 1 re f";
    let (holder, _) = parse(&doc, contents, Some(resources));
    let colors: Vec<_> = holder
        .page_objects()
        .iter()
        .map(|object| {
            let state = object.color_state();
            (state.get_fill_color_ref(), state.get_stroke_color_ref())
        })
        .collect();
    // 0x00BBGGRR
    assert_eq!(colors[0].0 & 0xff, 0x80);
    assert_eq!(colors[0].1, 0xff);
    // The black of CMYK, though the colour space was replaced.
    assert_eq!(colors[1].0, 0x20_1f_23);
    assert_eq!(colors[2], colors[3]);
}
