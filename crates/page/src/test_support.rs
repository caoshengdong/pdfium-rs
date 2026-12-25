// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Helpers of the unit tests.

use std::rc::Rc;

use parser::{Array, Dictionary, Document, Name, Number, Object, Reference, Stream};

use crate::docpagedata::DocPageData;

/// What gtest's `EXPECT_FLOAT_EQ` accepts: equal within 4 units in the last
/// place, and neither a NaN.
pub(crate) fn float_eq(expected: f32, actual: f32) -> bool {
    if expected.is_nan() || actual.is_nan() {
        return false;
    }
    // The floats in order, as integers.
    let ordered = |v: f32| {
        let bits = i64::from(v.to_bits() & 0x7fff_ffff);
        if v.is_sign_negative() { -bits } else { bits }
    };
    (ordered(expected) - ordered(actual)).abs() <= 4
}

/// `EXPECT_FLOAT_EQ`
#[track_caller]
pub(crate) fn assert_float_eq(expected: f32, actual: f32) {
    assert!(
        float_eq(expected, actual),
        "expected {expected}, got {actual}"
    );
}

/// An array of numbers.
pub(crate) fn number_array(values: &[f32]) -> Rc<Array> {
    let array = Array::new();
    for value in values {
        array.append(Number::new_float(*value));
    }
    array
}

/// An array of names.
pub(crate) fn name_array(names: &[&str]) -> Rc<Array> {
    let array = Array::new();
    for name in names {
        array.append(Name::new(*name));
    }
    array
}

/// A dictionary of the given entries.
pub(crate) fn dict(entries: Vec<(&str, Object)>) -> Rc<Dictionary> {
    let dict = Dictionary::new();
    for (key, value) in entries {
        dict.set_for(key, value);
    }
    dict
}

/// A number object.
pub(crate) fn num(value: f32) -> Object {
    Number::new_float(value).into()
}

/// An integer object.
pub(crate) fn int(value: i32) -> Object {
    Number::new_int(value).into()
}

/// A name object.
pub(crate) fn name(value: &str) -> Object {
    Name::new(value).into()
}

/// An array of numbers, as an object.
pub(crate) fn nums(values: &[f32]) -> Object {
    number_array(values).into()
}

/// A stream of the given data and dictionary entries.
pub(crate) fn stream(data: &[u8], entries: Vec<(&str, Object)>) -> Rc<Stream> {
    Stream::from_data(data.to_vec(), dict(entries))
}

/// `CPDF_TestDocument`: an empty document that has page data.
pub(crate) fn test_document() -> Rc<Document> {
    Document::new(None, Some(DocPageData::new()))
}

/// A reference to a stream that is made an object of `doc`: what a stream
/// is in an array or a dictionary.
pub(crate) fn stream_ref(doc: &Document, data: &[u8], entries: Vec<(&str, Object)>) -> Object {
    let objnum = doc.add_indirect_object(stream(data, entries));
    Reference::new(Some(doc.holder()), objnum).into()
}
