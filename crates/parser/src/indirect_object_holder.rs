// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_indirect_object_holder.cpp,
// cpdf_indirect_object_holder.h

//! The indirect objects of a document.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::rc::Rc;

use crate::object::{INVALID_OBJ_NUM, Object};

/// `FilterInvalidObjNum`
fn filter_invalid_obj_num(obj: Option<&Object>) -> Option<Object> {
    obj.filter(|obj| obj.get_obj_num() != INVALID_OBJ_NUM)
        .cloned()
}

/// What `CPDF_IndirectObjectHolder::ParseIndirectObject` is overridden with.
type ParseIndirectObject = Rc<dyn Fn(u32) -> Option<Object>>;

/// `CPDF_IndirectObjectHolder`: the indirect objects of a document by object
/// number, parsed when they are first asked for.
///
/// In PDFium the document is a subclass and overrides `ParseIndirectObject`.
/// Here a document has a holder and gives it the function that parses, with
/// [`set_parse_indirect_object`](Self::set_parse_indirect_object). A holder
/// is always in an `Rc`, which is what a [`Reference`](crate::Reference)
/// points to.
///
/// Left out: the `ByteStringPool`, and with it `New` (an object is made with
/// its own constructor) and `NewIndirect` (make the object, then
/// [`add_indirect_object`](Self::add_indirect_object)).
#[derive(Default)]
pub struct IndirectObjectHolder {
    last_obj_num: Cell<u32>,
    /// An entry without an object is one that is being parsed.
    indirect_objs: RefCell<BTreeMap<u32, Option<Object>>>,
    parse_indirect_object: RefCell<Option<ParseIndirectObject>>,
}

impl std::fmt::Debug for IndirectObjectHolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IndirectObjectHolder")
            .field("last_obj_num", &self.last_obj_num.get())
            .field("objects", &self.indirect_objs.borrow().len())
            .finish()
    }
}

impl IndirectObjectHolder {
    /// `CPDF_IndirectObjectHolder()`
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    /// Sets what `ParseIndirectObject` does: the override of a subclass in
    /// PDFium. Without it no object is parsed.
    pub fn set_parse_indirect_object(&self, parse: impl Fn(u32) -> Option<Object> + 'static) {
        *self.parse_indirect_object.borrow_mut() = Some(Rc::new(parse));
    }

    /// `CPDF_IndirectObjectHolder::GetIndirectObject`: the object if it has
    /// been parsed or added.
    pub fn get_indirect_object(&self, objnum: u32) -> Option<Object> {
        filter_invalid_obj_num(self.indirect_objs.borrow().get(&objnum)?.as_ref())
    }

    /// `CPDF_IndirectObjectHolder::GetOrParseIndirectObject`: the object,
    /// which is parsed if it has not been yet. `None` if there is no such
    /// object, or if it is being parsed right now.
    pub fn get_or_parse_indirect_object(&self, objnum: u32) -> Option<Object> {
        if objnum == 0 || objnum == INVALID_OBJ_NUM {
            return None;
        }

        // Add item anyway to prevent recursively parsing of same object.
        match self.indirect_objs.borrow_mut().entry(objnum) {
            Entry::Occupied(entry) => return filter_invalid_obj_num(entry.get().as_ref()),
            Entry::Vacant(entry) => {
                entry.insert(None);
            }
        }

        let Some(new_obj) = self.parse_indirect_object(objnum) else {
            self.indirect_objs.borrow_mut().remove(&objnum);
            return None;
        };

        new_obj.set_obj_num(objnum);
        self.last_obj_num.set(self.last_obj_num.get().max(objnum));
        self.indirect_objs
            .borrow_mut()
            .insert(objnum, Some(new_obj.clone()));
        Some(new_obj)
    }

    /// `CPDF_IndirectObjectHolder::ParseIndirectObject`
    fn parse_indirect_object(&self, objnum: u32) -> Option<Object> {
        let parse = self.parse_indirect_object.borrow().clone()?;
        parse(objnum)
    }

    /// `CPDF_IndirectObjectHolder::AddIndirectObject`: keeps `obj`, which
    /// must be an inline object (PDFium `CHECK`s it), and returns its new
    /// object number.
    pub fn add_indirect_object(&self, obj: impl Into<Object>) -> u32 {
        let obj = obj.into();
        assert_eq!(obj.get_obj_num(), 0);
        let objnum = self.last_obj_num.get().wrapping_add(1);
        self.last_obj_num.set(objnum);
        obj.set_obj_num(objnum);
        self.indirect_objs.borrow_mut().insert(objnum, Some(obj));
        objnum
    }

    /// `CPDF_IndirectObjectHolder::ReplaceIndirectObjectIfHigherGeneration`:
    /// if `obj` has a higher generation number than the object of that
    /// number, or there is none, keeps `obj` and returns true.
    pub fn replace_indirect_object_if_higher_generation(
        &self,
        objnum: u32,
        obj: Option<Object>,
    ) -> bool {
        debug_assert!(objnum != 0);
        let Some(obj) = obj else {
            return false;
        };
        if objnum == INVALID_OBJ_NUM {
            return false;
        }

        let mut indirect_objs = self.indirect_objs.borrow_mut();
        let obj_holder = indirect_objs.entry(objnum).or_insert(None);
        let old_object = filter_invalid_obj_num(obj_holder.as_ref());
        if let Some(old_object) = old_object
            && obj.get_gen_num() <= old_object.get_gen_num()
        {
            return false;
        }
        obj.set_obj_num(objnum);
        *obj_holder = Some(obj);
        self.last_obj_num.set(self.last_obj_num.get().max(objnum));
        true
    }

    /// `CPDF_IndirectObjectHolder::DeleteIndirectObject`
    pub fn delete_indirect_object(&self, objnum: u32) {
        let mut indirect_objs = self.indirect_objs.borrow_mut();
        let Some(entry) = indirect_objs.get(&objnum) else {
            return;
        };
        if filter_invalid_obj_num(entry.as_ref()).is_none() {
            return;
        }
        indirect_objs.remove(&objnum);
    }

    /// `CPDF_IndirectObjectHolder::GetLastObjNum`
    #[inline]
    pub fn get_last_obj_num(&self) -> u32 {
        self.last_obj_num.get()
    }

    /// `CPDF_IndirectObjectHolder::SetLastObjNum`
    #[inline]
    pub fn set_last_obj_num(&self, objnum: u32) {
        self.last_obj_num.set(objnum);
    }

    /// `begin()` and `end()`: the objects held, by object number. An object
    /// that is being parsed is `None`.
    pub fn objects(&self) -> Vec<(u32, Option<Object>)> {
        self.indirect_objs
            .borrow()
            .iter()
            .map(|(&objnum, obj)| (objnum, obj.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium:
    // core/fpdfapi/parser/cpdf_indirect_object_holder_unittest.cpp

    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::object::Null;
    use crate::{Array, Dictionary};

    /// `MockIndirectObjectHolder`: a holder whose `ParseIndirectObject` is
    /// `parse`, and which counts the calls of it.
    fn mock_holder(
        parse: impl Fn(&IndirectObjectHolder, u32) -> Option<Object> + 'static,
    ) -> (Rc<IndirectObjectHolder>, Rc<Cell<u32>>) {
        let holder = IndirectObjectHolder::new();
        let calls = Rc::new(Cell::new(0));
        let calls_in = Rc::clone(&calls);
        let weak = Rc::downgrade(&holder);
        holder.set_parse_indirect_object(move |objnum| {
            calls_in.set(calls_in.get() + 1);
            let holder = weak.upgrade()?;
            parse(&holder, objnum)
        });
        (holder, calls)
    }

    #[test]
    fn indirect_object_holder_test_recursive_parse_of_same_object() {
        // ParseIndirectObject should not be called again on recursively same
        // object parse request.
        let (holder, calls) = mock_holder(|holder, objnum| {
            let same_parse = holder.get_or_parse_indirect_object(objnum);
            assert!(same_parse.is_none());
            Some(Object::Null(Null::new()))
        });

        assert!(holder.get_or_parse_indirect_object(1000).is_some());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn indirect_object_holder_test_get_object_methods() {
        const OBJ_NUM: u32 = 1000;
        let (holder, calls) = mock_holder(|_, _| Some(Object::Null(Null::new())));

        assert!(holder.get_indirect_object(OBJ_NUM).is_none());
        assert_eq!(calls.get(), 0);

        assert!(holder.get_or_parse_indirect_object(OBJ_NUM).is_some());
        assert_eq!(calls.get(), 1);

        assert!(holder.get_indirect_object(OBJ_NUM).is_some());
        assert_eq!(calls.get(), 1);

        assert_eq!(
            holder.get_indirect_object(OBJ_NUM).unwrap().get_obj_num(),
            OBJ_NUM
        );
    }

    #[test]
    fn indirect_object_holder_test_parse_invalid_obj_num() {
        let (holder, calls) = mock_holder(|_, _| Some(Object::Null(Null::new())));

        assert!(
            holder
                .get_or_parse_indirect_object(INVALID_OBJ_NUM)
                .is_none()
        );
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn indirect_object_holder_test_replace_object_with_invalid_obj_num() {
        let (holder, calls) = mock_holder(|_, _| Some(Object::Null(Null::new())));

        assert!(!holder.replace_indirect_object_if_higher_generation(
            INVALID_OBJ_NUM,
            Some(Object::Null(Null::new()))
        ));
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn indirect_object_holder_test_template_new_methods() {
        let (holder, _) = mock_holder(|_, _| None);

        let dict = Dictionary::new();
        holder.add_indirect_object(dict.clone());
        let array = Array::new();
        holder.add_indirect_object(array.clone());
        holder.delete_indirect_object(dict.get_obj_num());
        holder.delete_indirect_object(array.get_obj_num());

        // The objects are kept by their own handles.
        assert!(Object::from(dict).is_dictionary());
        assert!(Object::from(array).is_array());
    }
}
