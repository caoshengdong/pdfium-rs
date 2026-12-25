// Copyright 2018 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fpdfapi/render/cpdf_docrenderdata_unittest.cpp

use page::docpagedata::DocPageData;
use parser::{Array, Dictionary, Name, Number, Reference, Stream};

use super::*;

#[rustfmt::skip]
const EXPECTED_TYPE0_FUNCTION_SAMPLES: [u8; 256] = [
    25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25,
    25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25,
    25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25,
    25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25,
    25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25,
    25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25,
    25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25,
    25, 25, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26,
    26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26,
    26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26,
    26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26, 26,
];

#[rustfmt::skip]
const EXPECTED_TYPE2_FUNCTION_SAMPLES: [u8; 256] = [
    26, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 24, 24, 24,
    24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 23, 23, 23, 23, 23, 23, 23,
    23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 23, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22, 22,
    22, 22, 22, 22, 22, 22, 22, 22, 22, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21, 21,
    21, 21, 21, 21, 21, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20, 20,
    20, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 18, 18, 18, 18,
    18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 17, 17, 17, 17, 17, 17, 17, 17,
    17, 17, 17, 17, 17, 17, 17, 17, 17, 17, 17, 17, 16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 16,
    16, 16, 16, 16, 16, 16, 16, 16, 16, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15,
    15, 15, 15, 15, 15, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14,
    14, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13, 13,
];

#[rustfmt::skip]
const EXPECTED_TYPE4_FUNCTION_SAMPLES: [u8; 256] = [
    0, 3, 6, 9, 13, 16, 19, 22, 25, 28, 31, 34, 37, 40, 43, 46, 49, 52, 55, 58, 60, 63, 66, 68, 71,
    74, 76, 79, 81, 84, 86, 88, 90, 93, 95, 97, 99, 101, 103, 105, 106, 108, 110, 111, 113, 114,
    115, 117, 118, 119, 120, 121, 122, 123, 124, 125, 125, 126, 126, 127, 127, 127, 127, 127, 127,
    127, 127, 127, 127, 126, 126, 125, 125, 124, 123, 123, 122, 121, 120, 119, 117, 116, 115, 113,
    112, 110, 109, 107, 105, 104, 102, 100, 98, 96, 94, 92, 89, 87, 85, 82, 80, 77, 75, 72, 70, 67,
    64, 62, 59, 56, 53, 50, 48, 45, 42, 39, 36, 33, 30, 27, 23, 20, 17, 14, 11, 8, 5, 2, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

fn numbers(values: &[f32]) -> Rc<Array> {
    let array = Array::new();
    for value in values {
        array.append(Number::new_float(*value));
    }
    array
}

fn function_dict(function_type: i32) -> Rc<Dictionary> {
    let dict = Dictionary::new();
    dict.set_for("FunctionType", Number::new_int(function_type));
    dict.set_for("Domain", numbers(&[0.0, 1.0]));
    dict
}

fn stream_reference(doc: &Rc<Document>, stream: Rc<Stream>) -> Rc<Reference> {
    let objnum = doc.add_indirect_object(stream);
    Reference::new(Some(doc.holder()), objnum)
}

fn create_type0_function_stream_reference(doc: &Rc<Document>) -> Rc<Reference> {
    let dict = function_dict(0);
    dict.set_for("BitsPerSample", Number::new_int(8));
    dict.set_for("Range", numbers(&[0.0, 0.5]));
    dict.set_for("Size", numbers(&[4.0]));
    stream_reference(doc, Stream::from_data(b"1234\0".to_vec(), dict))
}

fn create_type2_function_dict() -> Rc<Dictionary> {
    let dict = function_dict(2);
    dict.set_for("N", Number::new_int(1));
    dict.set_for("C0", numbers(&[0.1, 0.2, 0.8]));
    dict.set_for("C1", numbers(&[0.05, 0.01, 0.4]));
    dict
}

fn create_type4_function_stream(contents: &[u8]) -> Rc<Stream> {
    let dict = function_dict(4);
    dict.set_for("Range", numbers(&[-1.0, 1.0]));
    Stream::from_data(contents.to_vec(), dict)
}

fn create_type4_function_stream_reference(doc: &Rc<Document>) -> Rc<Reference> {
    stream_reference(
        doc,
        create_type4_function_stream(b"{ 360 mul sin 2 div }\0"),
    )
}

fn create_bad_type4_function_stream() -> Rc<Stream> {
    create_type4_function_stream(b"garbage\0")
}

fn create(obj: impl Into<Object>) -> Option<TransferFunc> {
    DocRenderData::create_transfer_func(&obj.into())
}

#[test]
fn transfer_function_one() {
    let func = create(create_type2_function_dict()).unwrap();
    assert!(!func.get_identity());
    assert_eq!(*func.get_samples_r(), EXPECTED_TYPE2_FUNCTION_SAMPLES);
    assert_eq!(*func.get_samples_g(), EXPECTED_TYPE2_FUNCTION_SAMPLES);
    assert_eq!(*func.get_samples_b(), EXPECTED_TYPE2_FUNCTION_SAMPLES);
    for (color, expected) in [
        (0x00ff_ffff, 0x000d_0d0d),
        (0x00ff_0000, 0x000d_1a1a),
        (0x0000_ff00, 0x001a_0d1a),
        (0x0000_00ff, 0x001a_1a0d),
        (0x00cc_cccc, 0x000f_0f0f),
        (0x0012_3456, 0x0019_1715),
        (0xffff_ffff, 0x000d_0d0d),
        (0xff00_0000, 0x001a_1a1a),
        (0xccff_ffff, 0x000d_0d0d),
        (0x9900_0000, 0x001a_1a1a),
    ] {
        assert_eq!(func.translate_color(color), expected);
    }
}

#[test]
fn transfer_function_array() {
    let doc = Document::new(None, None);
    let array = Array::new();
    array.append(create_type0_function_stream_reference(&doc));
    array.append(create_type2_function_dict());
    array.append(create_type4_function_stream_reference(&doc));
    let func = create(array).unwrap();
    assert!(!func.get_identity());
    assert_eq!(*func.get_samples_r(), EXPECTED_TYPE0_FUNCTION_SAMPLES);
    assert_eq!(*func.get_samples_g(), EXPECTED_TYPE2_FUNCTION_SAMPLES);
    assert_eq!(*func.get_samples_b(), EXPECTED_TYPE4_FUNCTION_SAMPLES);
    for (color, expected) in [
        (0x00ff_ffff, 0x0000_0d1a),
        (0x00ff_0000, 0x0000_1a19),
        (0x0000_ff00, 0x0000_0d19),
        (0x0000_00ff, 0x0000_1a1a),
        (0x00cc_cccc, 0x0000_0f1a),
        (0x0012_3456, 0x0037_1719),
        (0xffff_ffff, 0x0000_0d1a),
        (0xff00_0000, 0x0000_1a19),
        (0xccff_ffff, 0x0000_0d1a),
        (0x9900_0000, 0x0000_1a19),
    ] {
        assert_eq!(func.translate_color(color), expected);
    }
}

#[test]
fn transfer_function_clamping() {
    // Type 2 exponential function: f(x) = C0 + x^N * (C1 - C0).
    // With C0 = -1.0, C1 = 2.0, N = 1:
    // f(0.0) = -1.0 (negative, underflow)
    // f(0.5) = 0.5
    // f(1.0) = 2.0 (greater than 1.0, overflow)
    let dict = function_dict(2);
    dict.set_for("N", Number::new_int(1));
    dict.set_for("C0", numbers(&[-1.0]));
    dict.set_for("C1", numbers(&[2.0]));
    let func = create(dict).unwrap();
    assert!(!func.get_identity());
    for samples in [
        func.get_samples_r(),
        func.get_samples_g(),
        func.get_samples_b(),
    ] {
        // Input 0 gives -1.0f, clamped to 0.
        assert_eq!(samples[0], 0);
        // Input 128 gives 0.505882f -> 129.
        assert_eq!(samples[128], 129);
        // Input 255 gives 2.0f, clamped to 255.
        assert_eq!(samples[255], 255);
    }
}

#[test]
fn bad_transfer_functions() {
    assert!(create(create_bad_type4_function_stream()).is_none());
    assert!(create(Array::new()).is_none());

    let doc = Document::new(None, None);
    let array = Array::new();
    array.append(create_type0_function_stream_reference(&doc));
    array.append(create_type2_function_dict());
    array.append(stream_reference(&doc, create_bad_type4_function_stream()));
    assert!(create(array).is_none());
}

// Not in PDFium.
#[test]
fn from_document_and_weak_functions() {
    let render_data = DocRenderData::new();
    let doc = Document::new(Some(render_data.clone()), Some(DocPageData::new()));
    let from_doc = DocRenderData::from_document(&doc).unwrap();
    assert!(Rc::ptr_eq(&from_doc, &render_data));
    assert!(DocRenderData::from_document(&Document::new(None, None)).is_none());

    let dict = Object::from(create_type2_function_dict());
    let func = render_data.get_transfer_func(&dict).unwrap();
    let again = render_data.get_transfer_func(&dict).unwrap();
    assert!(Rc::ptr_eq(&func, &again));
    drop((func, again));
    assert!(
        render_data.transfer_func_map.borrow()[&object_addr(&dict)]
            .1
            .upgrade()
            .is_none()
    );
    assert!(render_data.get_transfer_func(&dict).is_some());
    assert!(
        render_data
            .get_transfer_func(&Name::new("Identity").into())
            .is_none()
    );
}
