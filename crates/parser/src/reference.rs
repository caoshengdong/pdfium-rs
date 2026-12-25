// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_reference.cpp, cpdf_reference.h

//! References to indirect objects.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};

use fxcrt::ByteString;

use crate::dictionary::Dictionary;
use crate::indirect_object_holder::IndirectObjectHolder;
use crate::object::{Object, ObjectNumbers, impl_object_numbers, rc_addr};

/// `CPDF_Reference`: the number of an indirect object, and the holder that
/// has it or can parse it.
///
/// PDFium keeps an unowned pointer to the holder. Here the reference is
/// weak: a reference that outlives its document points to nothing.
#[derive(Debug)]
pub struct Reference {
    numbers: ObjectNumbers,
    obj_list: RefCell<Option<Weak<IndirectObjectHolder>>>,
    ref_obj_num: Cell<u32>,
}

impl_object_numbers!(Reference);

impl Reference {
    pub(crate) fn numbers(&self) -> &ObjectNumbers {
        &self.numbers
    }

    /// `CPDF_Reference(CPDF_IndirectObjectHolder* doc, uint32_t objnum)`
    pub fn new(doc: Option<&Rc<IndirectObjectHolder>>, objnum: u32) -> Rc<Self> {
        Rc::new(Reference {
            numbers: ObjectNumbers::default(),
            obj_list: RefCell::new(doc.map(Rc::downgrade)),
            ref_obj_num: Cell::new(objnum),
        })
    }

    fn holder(&self) -> Option<Rc<IndirectObjectHolder>> {
        self.obj_list.borrow().as_ref().and_then(Weak::upgrade)
    }

    /// `CPDF_Reference::GetRefObjNum`
    #[inline]
    pub fn get_ref_obj_num(&self) -> u32 {
        self.ref_obj_num.get()
    }

    /// `CPDF_Reference::HasIndirectObjectHolder`
    pub fn has_indirect_object_holder(&self) -> bool {
        self.obj_list.borrow().is_some()
    }

    /// `CPDF_Reference::SetRef`
    pub fn set_ref(&self, doc: Option<&Rc<IndirectObjectHolder>>, objnum: u32) {
        *self.obj_list.borrow_mut() = doc.map(Rc::downgrade);
        self.ref_obj_num.set(objnum);
    }

    /// `CPDF_Reference::GetDirectInternal` (`CPDF_Object::GetDirect`): the
    /// object referred to, which may be another reference.
    pub fn get_direct(&self) -> Option<Object> {
        self.holder()?
            .get_or_parse_indirect_object(self.ref_obj_num.get())
    }

    /// `CPDF_Reference::FastGetDirect`: the object referred to, unless it is
    /// another reference.
    fn fast_get_direct(&self) -> Option<Object> {
        self.get_direct().filter(|obj| !obj.is_reference())
    }

    /// `CPDF_Reference::GetString`
    pub fn get_string(&self) -> ByteString {
        self.fast_get_direct()
            .map(|obj| obj.get_string())
            .unwrap_or_default()
    }

    /// `CPDF_Reference::GetNumber`
    pub fn get_number(&self) -> f32 {
        self.fast_get_direct().map_or(0.0, |obj| obj.get_number())
    }

    /// `CPDF_Reference::GetInteger`
    pub fn get_integer(&self) -> i32 {
        self.fast_get_direct().map_or(0, |obj| obj.get_integer())
    }

    /// `CPDF_Reference::GetDictInternal` (`CPDF_Object::GetDict`)
    pub fn get_dict(&self) -> Option<Rc<Dictionary>> {
        self.fast_get_direct()?.get_dict()
    }

    /// `CPDF_Reference::CloneNonCyclic`
    pub(crate) fn clone_non_cyclic(
        self: &Rc<Self>,
        direct: bool,
        visited: &mut HashSet<usize>,
    ) -> Option<Object> {
        visited.insert(rc_addr(self));
        if !direct {
            return Some(Object::Reference(Rc::new(Reference {
                numbers: ObjectNumbers::default(),
                obj_list: RefCell::new(self.obj_list.borrow().clone()),
                ref_obj_num: Cell::new(self.ref_obj_num.get()),
            })));
        }
        let direct_obj = self.get_direct()?;
        if visited.contains(&direct_obj.addr()) {
            return None;
        }
        direct_obj.clone_non_cyclic(true, visited)
    }
}
