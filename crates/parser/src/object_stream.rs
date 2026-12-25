// Copyright 2018 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_object_stream.cpp,
// cpdf_object_stream.h

//! Objects that are kept in a stream.

use std::rc::Rc;

use fxcrt::safe_types::{FileSize, FxSafeFileSize};
use fxcrt::stream::{ReadOnlySpanStream, SeekableReadStream};

use crate::indirect_object_holder::IndirectObjectHolder;
use crate::object::Object;
use crate::parser::MAX_OBJECT_NUMBER;
use crate::stream::Stream;
use crate::stream_acc::StreamAcc;
use crate::syntax_parser::SyntaxParser;
use crate::utility::validate_dict_type;

/// `IsObjectStream`
fn is_object_stream(stream: &Stream) -> bool {
    // See ISO 32000-1:2008 spec, table 16.
    let stream_dict = stream.get_dict();
    if !validate_dict_type(Some(&stream_dict), b"ObjStm") {
        return false;
    }

    match stream_dict.get_number_for("N") {
        Some(number_of_objects)
            if number_of_objects.is_integer()
                && number_of_objects.get_integer() >= 0
                && number_of_objects.get_integer() <= MAX_OBJECT_NUMBER as i32 => {}
        _ => return false,
    }

    match stream_dict.get_number_for("First") {
        Some(first_object_offset)
            if first_object_offset.is_integer() && first_object_offset.get_integer() >= 0 => {}
        _ => return false,
    }

    true
}

/// `CPDF_ObjectStream::ObjectInfo`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectInfo {
    pub obj_num: u32,
    pub obj_offset: u32,
}

impl ObjectInfo {
    /// `ObjectInfo(uint32_t obj_num, uint32_t obj_offset)`
    pub fn new(obj_num: u32, obj_offset: u32) -> Self {
        ObjectInfo {
            obj_num,
            obj_offset,
        }
    }
}

/// `CPDF_ObjectStream`: implementation of logic of PDF "Object Streams".
/// See ISO 32000-1:2008 spec, section 7.5.7.
pub struct ObjectStream {
    data_stream: Rc<ReadOnlySpanStream>,
    first_object_offset: i32,
    object_info: Vec<ObjectInfo>,
}

impl std::fmt::Debug for ObjectStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ObjectStream")
            .field("first_object_offset", &self.first_object_offset)
            .field("object_info", &self.object_info)
            .finish()
    }
}

impl ObjectStream {
    /// `CPDF_ObjectStream::Create`: `None` if `stream` does not have the
    /// dictionary of an object stream.
    pub fn create(stream: Option<Rc<Stream>>) -> Option<Box<ObjectStream>> {
        let stream = stream?;
        if !is_object_stream(&stream) {
            return None;
        }
        Some(Box::new(Self::new(stream)))
    }

    /// `CPDF_ObjectStream(RetainPtr<const CPDF_Stream> obj_stream)`
    fn new(obj_stream: Rc<Stream>) -> Self {
        let dict = obj_stream.get_dict();
        let first_object_offset = dict.get_integer_for("First");

        // `Init`
        let mut stream_acc = StreamAcc::new(obj_stream);
        stream_acc.load_all_data_filtered();
        let data_stream = stream_acc.data_stream();
        let syntax = SyntaxParser::new(data_stream.clone());
        let object_count = dict.get_integer_for("N");
        let mut object_info = Vec::new();
        let mut i = object_count;
        while i > 0 {
            if syntax.get_pos() >= data_stream.get_size() {
                break;
            }

            let obj_num = syntax.get_direct_num();
            let obj_offset = syntax.get_direct_num();
            i -= 1;
            if obj_num == 0 {
                continue;
            }

            object_info.push(ObjectInfo::new(obj_num, obj_offset));
        }

        ObjectStream {
            data_stream,
            first_object_offset,
            object_info,
        }
    }

    /// `CPDF_ObjectStream::ParseObject`: the object with the number
    /// `obj_number`, if it is the one at `archive_obj_index` in the stream.
    pub fn parse_object(
        &self,
        obj_list: Option<&Rc<IndirectObjectHolder>>,
        obj_number: u32,
        archive_obj_index: u32,
    ) -> Option<Object> {
        let info = self.object_info.get(archive_obj_index as usize)?;
        if info.obj_num != obj_number {
            return None;
        }

        let result = self.parse_object_at_offset(obj_list, info.obj_offset)?;
        result.set_obj_num(obj_number);
        Some(result)
    }

    /// `object_info`
    pub fn object_info(&self) -> &[ObjectInfo] {
        &self.object_info
    }

    /// `CPDF_ObjectStream::ParseObjectAtOffset`
    fn parse_object_at_offset(
        &self,
        obj_list: Option<&Rc<IndirectObjectHolder>>,
        object_offset: u32,
    ) -> Option<Object> {
        let mut offset_in_stream = FxSafeFileSize::new(self.first_object_offset as FileSize);
        offset_in_stream += object_offset;
        let offset_in_stream = offset_in_stream.value()?;

        if offset_in_stream >= self.data_stream.get_size() {
            return None;
        }

        let syntax = SyntaxParser::new(self.data_stream.clone());
        syntax.set_pos(offset_in_stream);
        syntax.get_object_body(obj_list)
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/parser/cpdf_object_stream_unittest.cpp

    use super::*;
    use crate::dictionary::Dictionary;
    use crate::object::{Name, Number};
    use crate::string::String as PdfString;

    const NORMAL_STREAM_CONTENT: &[u8] = b"10 0 11 14 12 21<</Name /Foo>>[1 2 3]4";
    const NORMAL_STREAM_CONTENT_OFFSET: i32 = 16;

    /// The dictionary of an object stream with `N` and `First`.
    fn obj_stm_dict(n: i32, first: i32) -> Rc<Dictionary> {
        let dict = Dictionary::new();
        dict.set_for("Type", Name::new("ObjStm"));
        dict.set_for("N", Number::new_int(n));
        dict.set_for("First", Number::new_int(first));
        dict
    }

    fn create(contents: &[u8], dict: Rc<Dictionary>) -> Option<Box<ObjectStream>> {
        ObjectStream::create(Some(Stream::from_data(contents.to_vec(), dict)))
    }

    fn infos(pairs: &[(u32, u32)]) -> Vec<ObjectInfo> {
        pairs
            .iter()
            .map(|&(obj_num, obj_offset)| ObjectInfo::new(obj_num, obj_offset))
            .collect()
    }

    /// Parses an object and checks its numbers.
    fn parse(
        obj_stream: &ObjectStream,
        holder: &Rc<IndirectObjectHolder>,
        obj_number: u32,
        index: u32,
    ) -> Object {
        let obj = obj_stream
            .parse_object(Some(holder), obj_number, index)
            .unwrap();
        assert_eq!(obj.get_obj_num(), obj_number);
        assert_eq!(obj.get_gen_num(), 0);
        obj
    }

    #[test]
    fn object_stream_test_stream_dict_normal() {
        let dict = obj_stm_dict(3, NORMAL_STREAM_CONTENT_OFFSET);
        let obj_stream = create(NORMAL_STREAM_CONTENT, dict).unwrap();

        assert_eq!(
            obj_stream.object_info(),
            infos(&[(10, 0), (11, 14), (12, 21)])
        );

        // Check expected indices.
        let holder = IndirectObjectHolder::new();
        assert!(parse(&obj_stream, &holder, 10, 0).is_dictionary());
        assert!(parse(&obj_stream, &holder, 11, 1).is_array());
        assert!(parse(&obj_stream, &holder, 12, 2).is_number());

        // Check bad indices.
        assert!(obj_stream.parse_object(Some(&holder), 10, 1).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 10, 2).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 10, 3).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 11, 0).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 11, 2).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 11, 3).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 12, 0).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 12, 1).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 12, 3).is_none());
    }

    #[test]
    fn object_stream_test_stream_empty_dict() {
        assert!(create(NORMAL_STREAM_CONTENT, Dictionary::new()).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_no_type() {
        let dict = Dictionary::new();
        dict.set_for("N", Number::new_int(3));
        dict.set_for("First", Number::new_int(5));
        assert!(create(NORMAL_STREAM_CONTENT, dict).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_wrong_type() {
        let dict = Dictionary::new();
        dict.set_for("Type", PdfString::new("ObjStm".into()));
        dict.set_for("N", Number::new_int(3));
        dict.set_for("First", Number::new_int(5));
        assert!(create(NORMAL_STREAM_CONTENT, dict).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_wrong_type_value() {
        let dict = Dictionary::new();
        dict.set_for("Type", Name::new("ObjStmmmm"));
        dict.set_for("N", Number::new_int(3));
        dict.set_for("First", Number::new_int(5));
        assert!(create(NORMAL_STREAM_CONTENT, dict).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_no_count() {
        let dict = Dictionary::new();
        dict.set_for("Type", Name::new("ObjStm"));
        dict.set_for("First", Number::new_int(5));
        assert!(create(NORMAL_STREAM_CONTENT, dict).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_float_count() {
        let dict = obj_stm_dict(0, 5);
        dict.set_for("N", Number::new_float(2.2));
        assert!(create(NORMAL_STREAM_CONTENT, dict).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_negative_count() {
        assert!(create(NORMAL_STREAM_CONTENT, obj_stm_dict(-1, 5)).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_count_too_big() {
        assert!(create(NORMAL_STREAM_CONTENT, obj_stm_dict(999999999, 5)).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_no_offset() {
        let dict = Dictionary::new();
        dict.set_for("Type", Name::new("ObjStm"));
        dict.set_for("N", Number::new_int(3));
        assert!(create(NORMAL_STREAM_CONTENT, dict).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_float_offset() {
        let dict = obj_stm_dict(3, 0);
        dict.set_for("First", Number::new_float(5.5));
        assert!(create(NORMAL_STREAM_CONTENT, dict).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_negative_offset() {
        assert!(create(NORMAL_STREAM_CONTENT, obj_stm_dict(3, -5)).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_offset_too_big() {
        // The size of the C++ array, with its terminating zero.
        let too_big_offset = NORMAL_STREAM_CONTENT.len() as i32 + 1;
        let obj_stream = create(NORMAL_STREAM_CONTENT, obj_stm_dict(3, too_big_offset)).unwrap();

        assert_eq!(
            obj_stream.object_info(),
            infos(&[(10, 0), (11, 14), (12, 21)])
        );

        let holder = IndirectObjectHolder::new();
        assert!(obj_stream.parse_object(Some(&holder), 10, 0).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 11, 1).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 12, 2).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_too_few_count() {
        let dict = obj_stm_dict(2, NORMAL_STREAM_CONTENT_OFFSET);
        let obj_stream = create(NORMAL_STREAM_CONTENT, dict).unwrap();

        assert_eq!(obj_stream.object_info(), infos(&[(10, 0), (11, 14)]));

        let holder = IndirectObjectHolder::new();
        assert!(parse(&obj_stream, &holder, 10, 0).is_dictionary());
        assert!(parse(&obj_stream, &holder, 11, 1).is_array());

        assert!(obj_stream.parse_object(Some(&holder), 12, 2).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_too_many_object() {
        let dict = obj_stm_dict(9, NORMAL_STREAM_CONTENT_OFFSET);
        let obj_stream = create(NORMAL_STREAM_CONTENT, dict).unwrap();

        // TODO(thestig): Can this avoid finding object 2?
        assert_eq!(
            obj_stream.object_info(),
            infos(&[(10, 0), (11, 14), (12, 21), (2, 3)])
        );

        let holder = IndirectObjectHolder::new();
        assert!(obj_stream.parse_object(Some(&holder), 2, 0).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 2, 1).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 2, 2).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 2, 3).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 2, 4).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_garbage_obj_num() {
        const STREAM_CONTENT: &[u8] = b"10 0 hi 14 12 21<</Name /Foo>>[1 2 3]4";
        let obj_stream = create(STREAM_CONTENT, obj_stm_dict(3, 19)).unwrap();

        assert_eq!(obj_stream.object_info(), infos(&[(10, 0), (12, 21)]));
    }

    #[test]
    fn object_stream_test_stream_dict_garbage_object_offset() {
        const STREAM_CONTENT: &[u8] = b"10 0 11 hi 12 21<</Name /Foo>>[1 2 3]4";
        let obj_stream = create(STREAM_CONTENT, obj_stm_dict(3, 16)).unwrap();

        // TODO(thestig): Should object 11 be rejected?
        assert_eq!(
            obj_stream.object_info(),
            infos(&[(10, 0), (11, 0), (12, 21)])
        );

        let holder = IndirectObjectHolder::new();
        assert!(parse(&obj_stream, &holder, 10, 0).is_dictionary());
        assert!(parse(&obj_stream, &holder, 11, 1).is_dictionary());
    }

    #[test]
    fn object_stream_test_stream_dict_negative_object_offset() {
        const STREAM_CONTENT: &[u8] = b"10 0 11 -1 12 21<</Name /Foo>>[1 2 3]4";
        let obj_stream = create(STREAM_CONTENT, obj_stm_dict(3, 16)).unwrap();

        // TODO(thestig): Should object 11 be rejected?
        assert_eq!(
            obj_stream.object_info(),
            infos(&[(10, 0), (11, 4294967295), (12, 21)])
        );

        let holder = IndirectObjectHolder::new();
        assert!(obj_stream.parse_object(Some(&holder), 11, 1).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_object_offset_too_big() {
        const STREAM_CONTENT: &[u8] = b"10 0 11 999 12 21<</Name /Foo>>[1 2 3]4";
        let obj_stream = create(STREAM_CONTENT, obj_stm_dict(3, 17)).unwrap();

        // TODO(thestig): Should object 11 be rejected?
        assert_eq!(
            obj_stream.object_info(),
            infos(&[(10, 0), (11, 999), (12, 21)])
        );

        let holder = IndirectObjectHolder::new();
        assert!(obj_stream.parse_object(Some(&holder), 11, 1).is_none());
    }

    #[test]
    fn object_stream_test_stream_dict_duplicate_obj_num() {
        const STREAM_CONTENT: &[u8] = b"10 0 10 14 12 21<</Name /Foo>>[1 2 3]4";
        let obj_stream = create(STREAM_CONTENT, obj_stm_dict(3, 16)).unwrap();

        assert_eq!(
            obj_stream.object_info(),
            infos(&[(10, 0), (10, 14), (12, 21)])
        );

        let holder = IndirectObjectHolder::new();
        assert!(parse(&obj_stream, &holder, 10, 0).is_dictionary());
        assert!(parse(&obj_stream, &holder, 10, 1).is_array());

        assert!(obj_stream.parse_object(Some(&holder), 10, 2).is_none());
        assert!(obj_stream.parse_object(Some(&holder), 10, 3).is_none());

        assert!(parse(&obj_stream, &holder, 12, 2).is_number());
    }

    #[test]
    fn object_stream_test_stream_dict_unordered_object_numbers() {
        // ISO 32000-1:2008 spec. section 7.5.7, note 6 says there is no
        // restriction on object number ordering.
        const STREAM_CONTENT: &[u8] = b"11 0 12 14 10 21<</Name /Foo>>[1 2 3]4";
        let obj_stream = create(STREAM_CONTENT, obj_stm_dict(3, 16)).unwrap();

        assert_eq!(
            obj_stream.object_info(),
            infos(&[(11, 0), (12, 14), (10, 21)])
        );

        let holder = IndirectObjectHolder::new();
        assert!(parse(&obj_stream, &holder, 10, 2).is_number());
        assert!(parse(&obj_stream, &holder, 11, 0).is_dictionary());
        assert!(parse(&obj_stream, &holder, 12, 1).is_array());
    }

    #[test]
    fn object_stream_test_stream_dict_unordered_object_offsets() {
        // ISO 32000-1:2008 spec. section 7.5.7, says offsets shall be in
        // increasing order.
        // TODO(thestig): Should CPDF_ObjectStream check for this and reject
        // this object stream?
        const STREAM_CONTENT: &[u8] = b"10 21 11 0 12 14<</Name /Foo>>[1 2 3]4";
        let obj_stream = create(STREAM_CONTENT, obj_stm_dict(3, 16)).unwrap();

        assert_eq!(
            obj_stream.object_info(),
            infos(&[(10, 21), (11, 0), (12, 14)])
        );

        let holder = IndirectObjectHolder::new();
        assert!(parse(&obj_stream, &holder, 10, 0).is_number());
        assert!(parse(&obj_stream, &holder, 11, 1).is_dictionary());
        assert!(parse(&obj_stream, &holder, 12, 2).is_array());
    }
}
