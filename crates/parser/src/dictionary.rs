// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_dictionary.cpp,
// cpdf_dictionary.h

//! Dictionary objects.

use std::cell::{Ref, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use fxcrt::bytestring::AsByteStringView;
use fxcrt::{ByteString, FloatRect, Matrix};

use crate::array::Array;
use crate::indirect_object_holder::IndirectObjectHolder;
use crate::object::{
    Number, Object, ObjectNumbers, impl_object_numbers, rc_addr, to_array, to_number, to_stream,
    to_string,
};
use crate::stream::Stream;
use crate::string::String as PdfString;

/// `CPDF_Dictionary::DictMap`: the entries by key, in the order of the keys
/// as byte strings, which is the order PDFium goes through a dictionary in.
pub type DictMap = BTreeMap<ByteString, Object>;

/// `CPDF_Dictionary`.
///
/// A key is given as anything PDFium takes for a `ByteStringView`: a string
/// literal, a byte slice, a `ByteString`.
///
/// Which getters follow a reference is PDFium's: `get_dict_for`,
/// `get_array_for`, `get_stream_for`, `get_direct_object_for` and
/// `get_unicode_text_for` do; `get_integer_for`, `get_float_for` and
/// `get_byte_string_for` follow one reference and no chain of them;
/// `get_boolean_for`, `get_name_for`, `get_direct_integer_for`,
/// `get_number_for` and `get_string_for` only see what is in the dictionary
/// itself.
///
/// PDFium has `SetNewFor<T>(key, args)`, which makes the value; here the
/// value is made first and passed to [`set_for`](Self::set_for), which takes
/// anything that is an object (`dict.set_for("Type", Name::new("Page"))`).
#[derive(Default)]
pub struct Dictionary {
    numbers: ObjectNumbers,
    map: RefCell<DictMap>,
}

impl_object_numbers!(Dictionary);

impl std::fmt::Debug for Dictionary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map().entries(self.entries()).finish()
    }
}

impl Dictionary {
    pub(crate) fn numbers(&self) -> &ObjectNumbers {
        &self.numbers
    }

    /// `CPDF_Dictionary()`
    pub fn new() -> Rc<Self> {
        Rc::new(Dictionary::default())
    }

    /// `CPDF_Dictionary::CloneNonCyclic`
    pub(crate) fn clone_non_cyclic(
        self: &Rc<Self>,
        direct: bool,
        visited: &mut HashSet<usize>,
    ) -> Rc<Dictionary> {
        visited.insert(rc_addr(self));
        let copy = Dictionary::new();
        for (key, value) in self.entries() {
            if !visited.contains(&value.addr()) {
                let mut visited = visited.clone();
                if let Some(obj) = value.clone_non_cyclic(direct, &mut visited) {
                    copy.map.borrow_mut().insert(key, obj);
                }
            }
        }
        copy
    }

    /// `CPDF_Dictionary::IsLocked`: whether a [`DictionaryLocker`] is
    /// looking at the dictionary, in which case changing it panics, as it
    /// `CHECK`s in PDFium.
    pub fn is_locked(&self) -> bool {
        self.map.try_borrow_mut().is_err()
    }

    /// `CPDF_Dictionary::IsEmpty`
    pub fn is_empty(&self) -> bool {
        self.map.borrow().is_empty()
    }

    /// `CPDF_Dictionary::size`
    pub fn size(&self) -> usize {
        self.map.borrow().len()
    }

    /// The entries, as they are now, in the order of the keys: handles to
    /// the same objects. What a loop over a `CPDF_DictionaryLocker` goes
    /// through in PDFium, without the lock.
    pub fn entries(&self) -> Vec<(ByteString, Object)> {
        self.map
            .borrow()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    }

    /// `CPDF_Dictionary::GetObjectFor` (`GetMutableObjectFor`): the value
    /// itself, which may be a reference.
    pub fn get_object_for(&self, key: impl AsByteStringView) -> Option<Object> {
        self.map.borrow().get(key.as_byte_string_view()).cloned()
    }

    /// `CPDF_Dictionary::GetDirectObjectFor` (`GetMutableDirectObjectFor`):
    /// the value, or the object it refers to. `None` for a reference to
    /// nothing.
    pub fn get_direct_object_for(&self, key: impl AsByteStringView) -> Option<Object> {
        self.get_object_for(key)?.get_direct()
    }

    /// `CPDF_Dictionary::GetByteStringFor(key)`: the string form of the
    /// value, for any object that has one.
    pub fn get_byte_string_for(&self, key: impl AsByteStringView) -> ByteString {
        self.get_object_for(key)
            .map(|p| p.get_string())
            .unwrap_or_default()
    }

    /// `CPDF_Dictionary::GetByteStringFor(key, default_str)`: `default` when
    /// there is no such key.
    pub fn get_byte_string_for_or(
        &self,
        key: impl AsByteStringView,
        default: impl AsByteStringView,
    ) -> ByteString {
        match self.get_object_for(key) {
            Some(p) => p.get_string(),
            None => ByteString::from(default.as_byte_string_view()),
        }
    }

    /// `CPDF_Dictionary::GetUnicodeTextFor`
    pub fn get_unicode_text_for(&self, key: impl AsByteStringView) -> String {
        let mut p = self.get_object_for(key);
        if let Some(Object::Reference(reference)) = &p {
            p = reference.get_direct();
        }
        p.map(|p| p.get_unicode_text()).unwrap_or_default()
    }

    /// `CPDF_Dictionary::GetNameFor`: the string of a name that is in the
    /// dictionary itself. Useful when the PDF spec requires the value to be
    /// a name, i.e. /Foo and not (Foo).
    pub fn get_name_for(&self, key: impl AsByteStringView) -> ByteString {
        match self.get_object_for(key) {
            Some(Object::Name(p)) => p.get_string(),
            _ => ByteString::new(),
        }
    }

    /// `CPDF_Dictionary::GetBooleanFor`: the value of a boolean that is in
    /// the dictionary itself, `default` for anything else.
    pub fn get_boolean_for(&self, key: impl AsByteStringView, default: bool) -> bool {
        match self.get_object_for(key) {
            Some(Object::Boolean(p)) => p.get_integer() != 0,
            _ => default,
        }
    }

    /// `CPDF_Dictionary::GetIntegerFor(key)`
    pub fn get_integer_for(&self, key: impl AsByteStringView) -> i32 {
        self.get_object_for(key).map_or(0, |p| p.get_integer())
    }

    /// `CPDF_Dictionary::GetIntegerFor(key, default_int)`: `default` when
    /// there is no such key.
    pub fn get_integer_for_or(&self, key: impl AsByteStringView, default: i32) -> i32 {
        self.get_object_for(key)
            .map_or(default, |p| p.get_integer())
    }

    /// `CPDF_Dictionary::GetDirectIntegerFor`: the value of a number that is
    /// in the dictionary itself.
    pub fn get_direct_integer_for(&self, key: impl AsByteStringView) -> i32 {
        match self.get_object_for(key) {
            Some(Object::Number(p)) => p.get_integer(),
            _ => 0,
        }
    }

    /// `CPDF_Dictionary::GetFloatFor`
    pub fn get_float_for(&self, key: impl AsByteStringView) -> f32 {
        self.get_object_for(key).map_or(0.0, |p| p.get_number())
    }

    /// `CPDF_Dictionary::GetDictFor` (`GetMutableDictFor`): a dictionary, or
    /// the dictionary of a stream.
    pub fn get_dict_for(&self, key: impl AsByteStringView) -> Option<Rc<Dictionary>> {
        self.get_direct_object_for(key)?.get_dict()
    }

    /// `CPDF_Dictionary::GetOrCreateDictFor`
    pub fn get_or_create_dict_for(&self, key: impl AsByteStringView) -> Rc<Dictionary> {
        let key = key.as_byte_string_view();
        if let Some(result) = self.get_dict_for(key) {
            return result;
        }
        let result = Dictionary::new();
        self.set_for(key, &result);
        result
    }

    /// `CPDF_Dictionary::GetArrayFor` (`GetMutableArrayFor`)
    pub fn get_array_for(&self, key: impl AsByteStringView) -> Option<Rc<Array>> {
        to_array(self.get_direct_object_for(key))
    }

    /// `CPDF_Dictionary::GetOrCreateArrayFor`
    pub fn get_or_create_array_for(&self, key: impl AsByteStringView) -> Rc<Array> {
        let key = key.as_byte_string_view();
        if let Some(result) = self.get_array_for(key) {
            return result;
        }
        let result = Array::new();
        self.set_for(key, &result);
        result
    }

    /// `CPDF_Dictionary::GetStreamFor` (`GetMutableStreamFor`)
    pub fn get_stream_for(&self, key: impl AsByteStringView) -> Option<Rc<Stream>> {
        to_stream(self.get_direct_object_for(key))
    }

    /// `CPDF_Dictionary::GetNumberFor`: a number that is in the dictionary
    /// itself.
    pub fn get_number_for(&self, key: impl AsByteStringView) -> Option<Rc<Number>> {
        to_number(self.get_object_for(key))
    }

    /// `CPDF_Dictionary::GetStringFor`: a string that is in the dictionary
    /// itself.
    pub fn get_string_for(&self, key: impl AsByteStringView) -> Option<Rc<PdfString>> {
        to_string(self.get_object_for(key))
    }

    /// `CPDF_Dictionary::GetRectFor`
    pub fn get_rect_for(&self, key: impl AsByteStringView) -> FloatRect {
        self.get_array_for(key)
            .map(|array| array.get_rect())
            .unwrap_or_default()
    }

    /// `CPDF_Dictionary::GetMatrixFor`
    pub fn get_matrix_for(&self, key: impl AsByteStringView) -> Matrix {
        self.get_array_for(key)
            .map(|array| array.get_matrix())
            .unwrap_or_default()
    }

    /// `CPDF_Dictionary::KeyExist`
    pub fn key_exist(&self, key: impl AsByteStringView) -> bool {
        self.map.borrow().contains_key(key.as_byte_string_view())
    }

    /// `CPDF_Dictionary::GetKeys`: the keys, in order.
    pub fn get_keys(&self) -> Vec<ByteString> {
        self.map.borrow().keys().cloned().collect()
    }

    /// `CPDF_Dictionary::SetFor` (`SetNewFor`): stores `object` under `key`.
    /// It must be an inline object and not a stream, which is stored as a
    /// reference (PDFium `CHECK`s both).
    pub fn set_for(&self, key: impl AsByteStringView, object: impl Into<Object>) {
        let object = object.into();
        assert!(
            object.is_inline(),
            "a dictionary value must be an inline object"
        );
        assert!(!object.is_stream(), "a stream must be set as a reference");
        self.map
            .borrow_mut()
            .insert(ByteString::from(key.as_byte_string_view()), object);
    }

    /// `CPDF_Dictionary::SetFor` with an object that may be null: without an
    /// object, `key` is erased.
    pub fn set_for_option(&self, key: impl AsByteStringView, object: Option<Object>) {
        match object {
            Some(object) => self.set_for(key, object),
            None => {
                self.map.borrow_mut().remove(key.as_byte_string_view());
            }
        }
    }

    /// `CPDF_Dictionary::SetRectFor`
    pub fn set_rect_for(&self, key: impl AsByteStringView, rect: &FloatRect) {
        let array = Array::new();
        array.append(Number::new_float(rect.left));
        array.append(Number::new_float(rect.bottom));
        array.append(Number::new_float(rect.right));
        array.append(Number::new_float(rect.top));
        self.set_for(key, array);
    }

    /// `CPDF_Dictionary::SetMatrixFor`
    pub fn set_matrix_for(&self, key: impl AsByteStringView, matrix: &Matrix) {
        let array = Array::new();
        array.append(Number::new_float(matrix.a));
        array.append(Number::new_float(matrix.b));
        array.append(Number::new_float(matrix.c));
        array.append(Number::new_float(matrix.d));
        array.append(Number::new_float(matrix.e));
        array.append(Number::new_float(matrix.f));
        self.set_for(key, array);
    }

    /// `CPDF_Dictionary::ConvertToIndirectObjectFor`: makes the value an
    /// indirect object of `holder` and puts a reference to it in its place,
    /// unless it is a reference already.
    pub fn convert_to_indirect_object_for(
        &self,
        key: impl AsByteStringView,
        holder: &Rc<IndirectObjectHolder>,
    ) {
        let key = key.as_byte_string_view();
        let Some(obj) = self.get_object_for(key) else {
            return;
        };
        if obj.is_reference() {
            return;
        }

        holder.add_indirect_object(obj.clone());
        let reference = obj.make_reference(holder);
        if let Some(slot) = self.map.borrow_mut().get_mut(key) {
            *slot = Object::Reference(reference);
        }
    }

    /// `CPDF_Dictionary::RemoveFor`: takes the value of `key` out.
    pub fn remove_for(&self, key: impl AsByteStringView) -> Option<Object> {
        self.map.borrow_mut().remove(key.as_byte_string_view())
    }

    /// `CPDF_Dictionary::ReplaceKey`: moves the value of `oldkey` to
    /// `newkey`.
    pub fn replace_key(&self, oldkey: impl AsByteStringView, newkey: impl AsByteStringView) {
        let oldkey = oldkey.as_byte_string_view();
        let newkey = newkey.as_byte_string_view();
        let mut map = self.map.borrow_mut();
        if !map.contains_key(oldkey) || oldkey == newkey {
            return;
        }
        if let Some(value) = map.remove(oldkey) {
            map.insert(ByteString::from(newkey), value);
        }
    }
}

/// `CPDF_DictionaryLocker`: the entries of a dictionary, which cannot be
/// changed while this is alive.
pub struct DictionaryLocker<'a> {
    map: Ref<'a, DictMap>,
}

impl<'a> DictionaryLocker<'a> {
    /// `CPDF_DictionaryLocker(const CPDF_Dictionary* dict)`
    pub fn new(dict: &'a Dictionary) -> Self {
        DictionaryLocker {
            map: dict.map.borrow(),
        }
    }

    /// `begin()` to `end()`: the entries in the order of the keys.
    pub fn iter(&self) -> std::collections::btree_map::Iter<'_, ByteString, Object> {
        self.map.iter()
    }
}

impl<'a, 'b> IntoIterator for &'b DictionaryLocker<'a> {
    type Item = (&'b ByteString, &'b Object);
    type IntoIter = std::collections::btree_map::Iter<'b, ByteString, Object>;

    fn into_iter(self) -> Self::IntoIter {
        self.map.iter()
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/parser/cpdf_dictionary_unittest.cpp

    use super::*;

    #[test]
    fn dictionary_test_iterators() {
        let dict = Dictionary::new();
        dict.set_for("the-dictionary", Dictionary::new());
        dict.set_for("the-array", Array::new());
        dict.set_for("the-number", Number::new_int(42));

        let locked_dict = DictionaryLocker::new(&dict);
        assert!(dict.is_locked());
        let mut it = locked_dict.iter();

        let (key, value) = it.next().unwrap();
        assert_eq!(*key, ByteString::from("the-array"));
        assert!(value.is_array());

        let (key, value) = it.next().unwrap();
        assert_eq!(*key, ByteString::from("the-dictionary"));
        assert!(value.is_dictionary());

        let (key, value) = it.next().unwrap();
        assert_eq!(*key, ByteString::from("the-number"));
        assert!(value.is_number());

        assert!(it.next().is_none());
    }
}
