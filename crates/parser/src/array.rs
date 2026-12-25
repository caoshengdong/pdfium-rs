// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_array.cpp, cpdf_array.h

//! Array objects.

use std::cell::{Ref, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use fxcrt::{ByteString, FloatRect, Matrix};

use crate::dictionary::Dictionary;
use crate::indirect_object_holder::IndirectObjectHolder;
use crate::object::{
    Number, Object, ObjectNumbers, impl_object_numbers, rc_addr, to_array, to_number, to_stream,
    to_string,
};
use crate::stream::Stream;
use crate::string::String as PdfString;

/// `CPDF_Array`.
///
/// The getters tolerate indices out of bounds and give nothing, or the
/// default, for them.
///
/// PDFium has `AppendNew<T>(args)`, `SetNewAt<T>` and `InsertNewAt<T>`, which
/// make the element; here the element is made first and passed to
/// [`append`](Self::append), [`set_at`](Self::set_at) or
/// [`insert_at`](Self::insert_at), which take anything that is an object
/// (`array.append(Number::new_int(1))`).
#[derive(Default)]
pub struct Array {
    numbers: ObjectNumbers,
    objects: RefCell<Vec<Object>>,
}

impl_object_numbers!(Array);

impl std::fmt::Debug for Array {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.objects()).finish()
    }
}

impl Array {
    pub(crate) fn numbers(&self) -> &ObjectNumbers {
        &self.numbers
    }

    /// `CPDF_Array()`
    pub fn new() -> Rc<Self> {
        Rc::new(Array::default())
    }

    /// `CPDF_Array::CloneNonCyclic`
    pub(crate) fn clone_non_cyclic(
        self: &Rc<Self>,
        direct: bool,
        visited: &mut HashSet<usize>,
    ) -> Rc<Array> {
        visited.insert(rc_addr(self));
        let copy = Array::new();
        for value in self.objects() {
            if !visited.contains(&value.addr()) {
                let mut visited = visited.clone();
                if let Some(obj) = value.clone_non_cyclic(direct, &mut visited) {
                    copy.objects.borrow_mut().push(obj);
                }
            }
        }
        copy
    }

    /// `CPDF_Array::IsEmpty`
    pub fn is_empty(&self) -> bool {
        self.objects.borrow().is_empty()
    }

    /// `CPDF_Array::size`
    pub fn size(&self) -> usize {
        self.objects.borrow().len()
    }

    /// The elements, as they are now: handles to the same objects. What a
    /// loop over a `CPDF_ArrayLocker` goes through in PDFium, without the
    /// lock.
    pub fn objects(&self) -> Vec<Object> {
        self.objects.borrow().clone()
    }

    /// `CPDF_Array::GetObjectAt` (`GetMutableObjectAt`): the element itself,
    /// which may be a reference.
    pub fn get_object_at(&self, index: usize) -> Option<Object> {
        self.objects.borrow().get(index).cloned()
    }

    /// `CPDF_Array::GetDirectObjectAt` (`GetMutableDirectObjectAt`): the
    /// element, or the object it refers to. `None` for a reference to
    /// nothing.
    pub fn get_direct_object_at(&self, index: usize) -> Option<Object> {
        self.get_object_at(index)?.get_direct()
    }

    /// `CPDF_Array::GetByteStringAt`
    pub fn get_byte_string_at(&self, index: usize) -> ByteString {
        self.get_object_at(index)
            .map(|obj| obj.get_string())
            .unwrap_or_default()
    }

    /// `CPDF_Array::GetUnicodeTextAt`
    pub fn get_unicode_text_at(&self, index: usize) -> String {
        self.get_object_at(index)
            .map(|obj| obj.get_unicode_text())
            .unwrap_or_default()
    }

    /// `CPDF_Array::GetBooleanAt`: the value of a boolean that is in the
    /// array itself, `default` for anything else.
    pub fn get_boolean_at(&self, index: usize, default: bool) -> bool {
        match self.get_object_at(index) {
            Some(Object::Boolean(p)) => p.get_integer() != 0,
            _ => default,
        }
    }

    /// `CPDF_Array::GetIntegerAt`
    pub fn get_integer_at(&self, index: usize) -> i32 {
        self.get_object_at(index).map_or(0, |obj| obj.get_integer())
    }

    /// `CPDF_Array::GetFloatAt`
    pub fn get_float_at(&self, index: usize) -> f32 {
        self.get_object_at(index)
            .map_or(0.0, |obj| obj.get_number())
    }

    /// `CPDF_Array::GetDictAt` (`GetMutableDictAt`): a dictionary, or the
    /// dictionary of a stream.
    pub fn get_dict_at(&self, index: usize) -> Option<Rc<Dictionary>> {
        match self.get_direct_object_at(index)? {
            Object::Dictionary(dict) => Some(dict),
            Object::Stream(stream) => Some(stream.get_dict()),
            _ => None,
        }
    }

    /// `CPDF_Array::GetStreamAt` (`GetMutableStreamAt`)
    pub fn get_stream_at(&self, index: usize) -> Option<Rc<Stream>> {
        to_stream(self.get_direct_object_at(index))
    }

    /// `CPDF_Array::GetArrayAt` (`GetMutableArrayAt`)
    pub fn get_array_at(&self, index: usize) -> Option<Rc<Array>> {
        to_array(self.get_direct_object_at(index))
    }

    /// `CPDF_Array::GetNumberAt`: a number that is in the array itself.
    pub fn get_number_at(&self, index: usize) -> Option<Rc<Number>> {
        to_number(self.get_object_at(index))
    }

    /// `CPDF_Array::GetStringAt`: a string that is in the array itself.
    pub fn get_string_at(&self, index: usize) -> Option<Rc<PdfString>> {
        to_string(self.get_object_at(index))
    }

    /// `CPDF_Array::GetRect`: an array of four numbers as a rectangle, the
    /// empty rectangle for any other.
    pub fn get_rect(&self) -> FloatRect {
        let mut rect = FloatRect::default();
        if self.size() != 4 {
            return rect;
        }

        rect.left = self.get_float_at(0);
        rect.bottom = self.get_float_at(1);
        rect.right = self.get_float_at(2);
        rect.top = self.get_float_at(3);
        rect
    }

    /// `CPDF_Array::GetMatrix`: an array of six numbers as a matrix, the
    /// identity for any other.
    pub fn get_matrix(&self) -> Matrix {
        if self.size() != 6 {
            return Matrix::default();
        }

        Matrix::new(
            self.get_float_at(0),
            self.get_float_at(1),
            self.get_float_at(2),
            self.get_float_at(3),
            self.get_float_at(4),
            self.get_float_at(5),
        )
    }

    /// `CPDF_Array::Find`: the index of the first element that is `that`, or
    /// refers to it. `None` for `that` finds a reference to nothing.
    pub fn find(&self, that: Option<&Object>) -> Option<usize> {
        (0..self.size()).find(|&i| match (self.get_direct_object_at(i), that) {
            (Some(obj), Some(that)) => obj.ptr_eq(that),
            (None, None) => true,
            _ => false,
        })
    }

    /// `CPDF_Array::Contains`
    pub fn contains(&self, that: Option<&Object>) -> bool {
        self.find(that).is_some()
    }

    /// `CPDF_Array::Clear`
    pub fn clear(&self) {
        self.objects.borrow_mut().clear();
    }

    /// `CPDF_Array::RemoveAt`
    pub fn remove_at(&self, index: usize) {
        let mut objects = self.objects.borrow_mut();
        if index < objects.len() {
            objects.remove(index);
        }
    }

    /// `CPDF_Array::ConvertToIndirectObjectAt`: makes the element an
    /// indirect object of `holder` and puts a reference to it in its place,
    /// unless it is a reference already.
    pub fn convert_to_indirect_object_at(&self, index: usize, holder: &Rc<IndirectObjectHolder>) {
        let Some(obj) = self.get_object_at(index) else {
            return;
        };
        if obj.is_reference() {
            return;
        }

        holder.add_indirect_object(obj.clone());
        let reference = obj.make_reference(holder);
        if let Some(slot) = self.objects.borrow_mut().get_mut(index) {
            *slot = Object::Reference(reference);
        }
    }

    /// The `CHECK`s of `SetAtInternal`, `InsertAtInternal` and
    /// `AppendInternal`: an element is an inline object and not a stream,
    /// which is added as a reference.
    fn check_element(obj: &Object) {
        assert!(obj.is_inline(), "an array element must be an inline object");
        assert!(!obj.is_stream(), "a stream must be added as a reference");
    }

    /// `CPDF_Array::SetAt` (`SetNewAt`): overwrites the element at `index`
    /// with `object`, if it is in bounds. Returns whether it was.
    pub fn set_at(&self, index: usize, object: impl Into<Object>) -> bool {
        let object = object.into();
        Self::check_element(&object);
        let mut objects = self.objects.borrow_mut();
        match objects.get_mut(index) {
            Some(slot) => {
                *slot = object;
                true
            }
            None => false,
        }
    }

    /// `CPDF_Array::InsertAt` (`InsertNewAt`): inserts `object` at `index`,
    /// if that is at most the size of the array. Returns whether it was.
    pub fn insert_at(&self, index: usize, object: impl Into<Object>) -> bool {
        let object = object.into();
        Self::check_element(&object);
        let mut objects = self.objects.borrow_mut();
        if index > objects.len() {
            return false;
        }
        objects.insert(index, object);
        true
    }

    /// `CPDF_Array::Append` (`AppendNew`): adds `object` to the end of the
    /// array.
    pub fn append(&self, object: impl Into<Object>) {
        let object = object.into();
        Self::check_element(&object);
        self.objects.borrow_mut().push(object);
    }

    /// `CPDF_Array::IsLocked`: whether an [`ArrayLocker`] is looking at the
    /// array, in which case changing it panics, as it `CHECK`s in PDFium.
    pub fn is_locked(&self) -> bool {
        self.objects.try_borrow_mut().is_err()
    }
}

/// `CPDF_ArrayLocker`: the elements of an array, which cannot be changed
/// while this is alive.
pub struct ArrayLocker<'a> {
    objects: Ref<'a, Vec<Object>>,
}

impl<'a> ArrayLocker<'a> {
    /// `CPDF_ArrayLocker(const CPDF_Array* pArray)`
    pub fn new(array: &'a Array) -> Self {
        ArrayLocker {
            objects: array.objects.borrow(),
        }
    }

    /// `begin()` to `end()`
    pub fn iter(&self) -> std::slice::Iter<'_, Object> {
        self.objects.iter()
    }
}

impl<'a, 'b> IntoIterator for &'b ArrayLocker<'a> {
    type Item = &'b Object;
    type IntoIter = std::slice::Iter<'b, Object>;

    fn into_iter(self) -> Self::IntoIter {
        self.objects.iter()
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/parser/cpdf_array_unittest.cpp

    use super::*;
    use crate::object::Boolean;
    use crate::reference::Reference;

    #[test]
    fn array_test_get_boolean_at() {
        let arr = Array::new();
        arr.append(Boolean::new(true));
        arr.append(Boolean::new(false));
        arr.append(Number::new_int(100));
        arr.append(Number::new_int(0));

        assert_eq!(arr.size(), 4);
        assert!(arr.get_boolean_at(0, true));
        assert!(arr.get_boolean_at(0, false));
        assert!(!arr.get_boolean_at(1, true));
        assert!(!arr.get_boolean_at(1, false));
        assert!(arr.get_boolean_at(2, true));
        assert!(!arr.get_boolean_at(2, false));
        assert!(arr.get_boolean_at(3, true));
        assert!(!arr.get_boolean_at(3, false));
        assert!(arr.get_boolean_at(99, true));
        assert!(!arr.get_boolean_at(99, false));
    }

    #[test]
    fn array_test_remove_at() {
        {
            let arr = Array::new();
            for elem in 1..=10 {
                arr.append(Number::new_int(elem));
            }
            for _ in 0..3 {
                arr.remove_at(3);
            }
            let expected = [1, 2, 3, 7, 8, 9, 10];
            assert_eq!(arr.size(), expected.len());
            for (i, &e) in expected.iter().enumerate() {
                assert_eq!(arr.get_integer_at(i), e);
            }
            arr.remove_at(4);
            arr.remove_at(4);
            let expected2 = [1, 2, 3, 7, 10];
            assert_eq!(arr.size(), expected2.len());
            for (i, &e) in expected2.iter().enumerate() {
                assert_eq!(arr.get_integer_at(i), e);
            }
        }
        {
            // When the range is out of bound, RemoveAt() has no effect.
            let arr = Array::new();
            for elem in 1..=10 {
                arr.append(Number::new_int(elem));
            }
            assert_eq!(arr.size(), 10);
            arr.remove_at(11);
            assert_eq!(arr.size(), 10);
        }
    }

    #[test]
    fn array_test_clear() {
        let arr = Array::new();
        for elem in 1..=10 {
            arr.append(Number::new_int(elem));
        }
        assert_eq!(arr.size(), 10);
        arr.clear();
        assert_eq!(arr.size(), 0);
    }

    #[test]
    fn array_test_set_at_beyond() {
        let arr = Array::new();
        assert!(!arr.set_at(0, Number::new_int(0)));
        assert!(arr.insert_at(0, Number::new_int(0)));
        assert!(!arr.set_at(1, Number::new_int(0)));
    }

    #[test]
    fn array_test_insert_at() {
        let elems = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
        let arr = Array::new();
        for (i, &e) in elems.iter().enumerate() {
            arr.insert_at(i, Number::new_int(e));
        }
        assert_eq!(arr.size(), elems.len());
        for (i, &e) in elems.iter().enumerate() {
            assert_eq!(arr.get_integer_at(i), e);
        }
        arr.insert_at(3, Number::new_int(33));
        arr.insert_at(6, Number::new_int(55));
        arr.insert_at(12, Number::new_int(12));
        let expected = [1, 2, 3, 33, 4, 5, 55, 6, 7, 8, 9, 10, 12];
        assert_eq!(arr.size(), expected.len());
        for (i, &e) in expected.iter().enumerate() {
            assert_eq!(arr.get_integer_at(i), e);
        }
    }

    #[test]
    fn array_test_insert_at_beyond() {
        let arr = Array::new();
        assert!(!arr.insert_at(1, Number::new_int(0)));
        assert!(arr.insert_at(0, Number::new_int(0)));
        assert!(!arr.insert_at(2, Number::new_int(0)));
    }

    #[test]
    fn array_test_clone() {
        {
            // Basic case.
            let elems = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
            let arr = Array::new();
            for (i, &e) in elems.iter().enumerate() {
                arr.insert_at(i, Number::new_int(e));
            }
            let arr2 = to_array(Some(Object::from(&arr).deep_clone())).unwrap();
            assert_eq!(arr.size(), arr2.size());
            for i in 0..elems.len() {
                // Clone() always create new objects.
                assert!(
                    !arr.get_object_at(i)
                        .unwrap()
                        .ptr_eq(&arr2.get_object_at(i).unwrap())
                );
                assert_eq!(arr.get_integer_at(i), arr2.get_integer_at(i));
            }
        }
        {
            // Clone() with and without dereferencing reference objects.
            const NUM_OF_ROWS: usize = 3;
            const NUM_OF_COLUMNS: usize = 5;
            let elems: [[i32; NUM_OF_COLUMNS]; NUM_OF_ROWS] =
                [[1, 2, 3, 4, 5], [10, 9, 8, 7, 6], [11, 12, 13, 14, 15]];
            let arr = Array::new();
            // Indirect references to indirect objects.
            let obj_holder = IndirectObjectHolder::new();
            for (i, row) in elems.iter().enumerate() {
                let arr_elem = Array::new();
                for (j, &e) in row.iter().enumerate() {
                    let obj = Number::new_int(e);
                    // Starts object number from 1.
                    let obj_num = (i * NUM_OF_COLUMNS + j + 1) as u32;
                    assert!(
                        obj_holder.replace_indirect_object_if_higher_generation(
                            obj_num,
                            Some(obj.into())
                        )
                    );
                    arr_elem.insert_at(j, Reference::new(Some(&obj_holder), obj_num));
                }
                arr.insert_at(i, arr_elem);
            }
            assert_eq!(arr.size(), NUM_OF_ROWS);
            // Not dereferencing reference objects means just creating new
            // references instead of new copies of direct objects.
            let arr1 = to_array(Some(Object::from(&arr).deep_clone())).unwrap();
            assert_eq!(arr.size(), arr1.size());
            // Dereferencing reference objects creates new copies of direct
            // objects.
            let arr2 = to_array(Object::from(&arr).clone_direct_object()).unwrap();
            assert_eq!(arr.size(), arr2.size());
            for i in 0..NUM_OF_ROWS {
                let arr_elem = arr.get_object_at(i).unwrap();
                let arr1_elem = arr1.get_object_at(i).unwrap();
                let arr2_elem = arr2.get_object_at(i).unwrap();
                assert!(!arr_elem.ptr_eq(&arr1_elem));
                assert!(!arr_elem.ptr_eq(&arr2_elem));
                let arr_elem = arr_elem.as_array().unwrap();
                let arr1_elem = arr1_elem.as_array().unwrap();
                let arr2_elem = arr2_elem.as_array().unwrap();
                for j in 0..NUM_OF_COLUMNS {
                    let elem_obj = arr_elem.get_object_at(j).unwrap();
                    let elem_obj1 = arr1_elem.get_object_at(j).unwrap();
                    let elem_obj2 = arr2_elem.get_object_at(j).unwrap();
                    // Results from not deferencing reference objects.
                    assert!(!elem_obj.ptr_eq(&elem_obj1));
                    assert!(elem_obj1.is_reference());
                    assert!(
                        elem_obj
                            .get_direct()
                            .unwrap()
                            .ptr_eq(&elem_obj1.get_direct().unwrap())
                    );
                    assert_eq!(elem_obj.get_integer(), elem_obj1.get_integer());
                    // Results from deferencing reference objects.
                    assert!(!elem_obj.ptr_eq(&elem_obj2));
                    assert!(elem_obj2.is_number());
                    assert!(!elem_obj.get_direct().unwrap().ptr_eq(&elem_obj2));
                    assert_eq!(elem_obj.get_obj_num(), elem_obj2.get_obj_num());
                    assert_eq!(elem_obj.get_integer(), elem_obj2.get_integer());
                }
            }
            drop(arr);
            assert_eq!(arr1.size(), NUM_OF_ROWS);
            for (i, row) in elems.iter().enumerate() {
                for (j, &e) in row.iter().enumerate() {
                    // Results from not deferencing reference objects.
                    let elem_obj1 = arr1
                        .get_object_at(i)
                        .unwrap()
                        .as_array()
                        .unwrap()
                        .get_object_at(j)
                        .unwrap();
                    assert!(elem_obj1.is_reference());
                    assert_eq!(elem_obj1.get_integer(), e);
                    // Results from deferencing reference objects.
                    assert_eq!(
                        arr2.get_object_at(i)
                            .unwrap()
                            .as_array()
                            .unwrap()
                            .get_integer_at(j),
                        e
                    );
                }
            }
        }
    }

    #[test]
    fn array_test_find() {
        let arr = Array::new();
        let dict0 = Dictionary::new();
        let dict1 = Dictionary::new();
        let dict2 = Dictionary::new();
        arr.append(&dict0);
        arr.append(&dict1);

        assert_eq!(arr.find(None), None);
        assert_eq!(arr.find(Some(&Object::from(&dict0))), Some(0));
        assert_eq!(arr.find(Some(&Object::from(&dict1))), Some(1));
        assert_eq!(arr.find(Some(&Object::from(&dict2))), None);
    }

    #[test]
    fn array_test_contains() {
        let arr = Array::new();
        let dict0 = Dictionary::new();
        let dict1 = Dictionary::new();
        let dict2 = Dictionary::new();
        arr.append(&dict0);
        arr.append(&dict1);
        assert!(arr.contains(Some(&Object::from(&dict0))));
        assert!(arr.contains(Some(&Object::from(&dict1))));
        assert!(!arr.contains(Some(&Object::from(&dict2))));
    }

    #[test]
    fn array_test_iterator() {
        let elems = [
            -23, -11, 3, 455, 2345877, 0, 7895330, -12564334, 10000, -100000,
        ];
        let arr = Array::new();
        for (i, &e) in elems.iter().enumerate() {
            arr.insert_at(i, Number::new_int(e));
        }
        let mut index = 0;
        let locker = ArrayLocker::new(&arr);
        assert!(arr.is_locked());
        for it in &locker {
            assert_eq!(it.as_number().unwrap().get_integer(), elems[index]);
            index += 1;
        }
        assert_eq!(index, elems.len());
        drop(locker);
        assert!(!arr.is_locked());
    }
}
