// Copyright 2017 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_object_walker.cpp,
// cpdf_object_walker.h

//! Going through an object and all that is in it.

use std::rc::Rc;

use fxcrt::ByteString;

use crate::array::Array;
use crate::dictionary::Dictionary;
use crate::object::Object;
use crate::stream::Stream;

/// `CPDF_ObjectWalker::SubobjectIterator` and its subclasses
/// `StreamIterator`, `DictionaryIterator` and `ArrayIterator`.
///
/// PDFium locks a dictionary or an array while it is walked. Here the walk
/// goes through what was in it when the walk reached it.
enum SubobjectIterator {
    Stream {
        object: Rc<Stream>,
        is_started: bool,
        is_finished: bool,
    },
    Dictionary {
        object: Rc<Dictionary>,
        is_started: bool,
        entries: Vec<(ByteString, Object)>,
        index: usize,
        dict_key: ByteString,
    },
    Array {
        object: Rc<Array>,
        is_started: bool,
        elements: Vec<Object>,
        index: usize,
    },
}

impl SubobjectIterator {
    /// `CPDF_ObjectWalker::MakeIterator`
    fn make(object: &Object) -> Option<SubobjectIterator> {
        match object {
            Object::Stream(stream) => Some(SubobjectIterator::Stream {
                object: Rc::clone(stream),
                is_started: false,
                is_finished: false,
            }),
            Object::Dictionary(dict) => Some(SubobjectIterator::Dictionary {
                object: Rc::clone(dict),
                is_started: false,
                entries: Vec::new(),
                index: 0,
                dict_key: ByteString::new(),
            }),
            Object::Array(array) => Some(SubobjectIterator::Array {
                object: Rc::clone(array),
                is_started: false,
                elements: Vec::new(),
                index: 0,
            }),
            _ => None,
        }
    }

    /// `IsStarted`
    fn is_started(&self) -> bool {
        match self {
            SubobjectIterator::Stream { is_started, .. }
            | SubobjectIterator::Dictionary { is_started, .. }
            | SubobjectIterator::Array { is_started, .. } => *is_started,
        }
    }

    /// `IsFinished`
    fn is_finished(&self) -> bool {
        match self {
            SubobjectIterator::Stream {
                is_started,
                is_finished,
                ..
            } => *is_started && *is_finished,
            SubobjectIterator::Dictionary {
                is_started,
                entries,
                index,
                ..
            } => *is_started && *index == entries.len(),
            SubobjectIterator::Array {
                is_started,
                elements,
                index,
                ..
            } => *is_started && *index == elements.len(),
        }
    }

    /// `object`
    fn object(&self) -> Object {
        match self {
            SubobjectIterator::Stream { object, .. } => Object::Stream(Rc::clone(object)),
            SubobjectIterator::Dictionary { object, .. } => Object::Dictionary(Rc::clone(object)),
            SubobjectIterator::Array { object, .. } => Object::Array(Rc::clone(object)),
        }
    }

    /// `Increment`, with `Start` and `IncrementImpl`
    fn increment(&mut self) -> Option<Object> {
        match self {
            SubobjectIterator::Stream {
                object,
                is_started,
                is_finished,
            } => {
                *is_started = true;
                if *is_finished {
                    return None;
                }
                *is_finished = true;
                Some(Object::Dictionary(object.get_dict()))
            }
            SubobjectIterator::Dictionary {
                object,
                is_started,
                entries,
                index,
                dict_key,
            } => {
                if !*is_started {
                    *entries = object.entries();
                    *is_started = true;
                }
                let (key, value) = entries.get(*index)?;
                *dict_key = key.clone();
                *index += 1;
                Some(value.clone())
            }
            SubobjectIterator::Array {
                object,
                is_started,
                elements,
                index,
            } => {
                if !*is_started {
                    *elements = object.objects();
                    *is_started = true;
                }
                let value = elements.get(*index)?;
                *index += 1;
                Some(value.clone())
            }
        }
    }

    /// `DictionaryIterator::dict_key`
    fn dict_key(&self) -> ByteString {
        match self {
            SubobjectIterator::Dictionary { dict_key, .. } => dict_key.clone(),
            _ => ByteString::new(),
        }
    }
}

/// `CPDF_ObjectWalker`: walk on all non-null sub-objects in an object in
/// depth, include itself, like in flat list.
///
/// A stream gives its dictionary; a reference is given as it is, and what it
/// refers to is not walked. `CPDF_NonConstObjectWalker` is the same walker
/// here: the objects it gives can be changed through their own methods.
pub struct ObjectWalker {
    next_object: Option<Object>,
    parent_object: Option<Object>,
    dict_key: ByteString,
    current_depth: usize,
    stack: Vec<SubobjectIterator>,
}

impl ObjectWalker {
    /// `CPDF_ObjectWalker(RetainPtr<const CPDF_Object> root)`
    pub fn new(root: impl Into<Option<Object>>) -> Self {
        ObjectWalker {
            next_object: root.into(),
            parent_object: None,
            dict_key: ByteString::new(),
            current_depth: 0,
            stack: Vec::new(),
        }
    }

    /// `CPDF_ObjectWalker::GetNext`: the next object, `None` when all have
    /// been given.
    pub fn get_next(&mut self) -> Option<Object> {
        while !self.stack.is_empty() || self.next_object.is_some() {
            if let Some(next_object) = self.next_object.take() {
                if let Some(new_iterator) = SubobjectIterator::make(&next_object) {
                    // Schedule walk within composite objects.
                    self.stack.push(new_iterator);
                }
                return Some(next_object);
            }

            let depth = self.stack.len();
            let Some(it) = self.stack.last_mut() else {
                break;
            };
            if it.is_finished() {
                self.stack.pop();
            } else {
                self.next_object = it.increment();
                let parent_object = it.object();
                self.dict_key = if parent_object.is_dictionary() {
                    it.dict_key()
                } else {
                    ByteString::new()
                };
                self.parent_object = Some(parent_object);
                self.current_depth = depth;
            }
        }
        self.dict_key = ByteString::new();
        self.current_depth = 0;
        None
    }

    /// `CPDF_ObjectWalker::SkipWalkIntoCurrentObject`: what is in the object
    /// that [`get_next`](Self::get_next) has just given is not walked.
    pub fn skip_walk_into_current_object(&mut self) {
        match self.stack.last() {
            Some(top) if !top.is_started() => {
                self.stack.pop();
            }
            _ => {}
        }
    }

    /// `current_depth`
    pub fn current_depth(&self) -> usize {
        self.current_depth
    }

    /// `GetParent`: the object that the last object given is in.
    pub fn get_parent(&self) -> Option<&Object> {
        self.parent_object.as_ref()
    }

    /// `dictionary_key`: the key of the last object given, if it is in a
    /// dictionary.
    pub fn dictionary_key(&self) -> &ByteString {
        &self.dict_key
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/parser/cpdf_object_walker_unittest.cpp

    use super::*;
    use crate::indirect_object_holder::IndirectObjectHolder;
    use crate::object::{Boolean, Null, Number};
    use crate::reference::Reference;
    use crate::string::String as PdfString;

    fn walk(object: impl Into<Object>) -> String {
        let mut result = Vec::new();
        let object: Object = object.into();
        let mut walker = ObjectWalker::new(object);
        while let Some(obj) = walker.get_next() {
            result.push(match obj {
                Object::Dictionary(_) => "Dict",
                Object::Array(_) => "Arr",
                Object::String(_) => "Str",
                Object::Boolean(_) => "Bool",
                Object::Stream(_) => "Stream",
                Object::Reference(_) => "Ref",
                Object::Number(_) => "Num",
                Object::Null(_) => "Null",
                Object::Name(_) => "Unknown",
            });
        }
        result.join(" ")
    }

    #[test]
    fn object_walker_test_simple() {
        assert_eq!(walk(Null::new()), "Null");
        assert_eq!(walk(Dictionary::new()), "Dict");
        assert_eq!(walk(Array::new()), "Arr");
        assert_eq!(walk(PdfString::new(ByteString::new())), "Str");
        assert_eq!(walk(Boolean::new(false)), "Bool");
        assert_eq!(walk(Stream::new(Dictionary::new())), "Stream Dict Num");
        assert_eq!(walk(Reference::new(None, 0)), "Ref");
    }

    #[test]
    fn object_walker_test_combined_object() {
        let holder = IndirectObjectHolder::new();
        let dict = Dictionary::new();
        dict.set_for("1", PdfString::new(ByteString::new()));
        dict.set_for("2", Boolean::new(false));
        let array = Array::new();
        array.append(Reference::new(None, 0));
        array.append(Null::new());
        let stream = Stream::new(Dictionary::new());
        let stream_object_number = holder.add_indirect_object(&stream);
        assert!(stream_object_number > 0);
        array.append(Reference::new(Some(&holder), stream_object_number));
        dict.set_for("3", array);
        assert_eq!(walk(dict), "Dict Str Bool Arr Ref Null Ref");
    }

    #[test]
    fn object_walker_test_get_parent() {
        let holder = IndirectObjectHolder::new();
        let level_4 = Number::new_int(0);
        let level_3 = Dictionary::new();
        level_3.set_for("Length", level_4);
        let level_2 = Stream::new(level_3);
        let level_2_object_number = holder.add_indirect_object(&level_2);
        assert!(level_2_object_number > 0);
        let level_1 = Array::new();
        level_1.append(Reference::new(Some(&holder), level_2_object_number));
        let level_0 = Dictionary::new();
        level_0.set_for("Array", level_1);

        // We have <</Array [ stream( << /Length 0 >>) ]>>
        // In this case each step will increase depth.
        // And on each step the prev object should be parent for current.
        let mut cur_parent: Option<Object> = None;
        let mut walker = ObjectWalker::new(Object::from(level_0));
        while let Some(obj) = walker.get_next() {
            match (&cur_parent, walker.get_parent()) {
                (Some(expected), Some(parent)) => assert!(expected.ptr_eq(parent)),
                (None, None) => {}
                _ => panic!("wrong parent"),
            }
            cur_parent = Some(obj);
        }
    }

    #[test]
    fn object_walker_test_skip_walk_into_current_object() {
        let root_array = Array::new();
        // Add 2 null objects into |root_array|. [ null1, null2 ]
        root_array.append(Null::new());
        root_array.append(Null::new());
        // |root_array| will contain 4 null objects after this.
        // [ null1, null2, [ null3, null4 ] ]
        root_array.append(Object::from(&root_array).deep_clone());

        let mut non_array_objects = 0;
        let root: Object = (&root_array).into();
        let mut walker = ObjectWalker::new(root.clone());
        while let Some(obj) = walker.get_next() {
            if !obj.ptr_eq(&root) && obj.is_array() {
                // skip other array except root.
                walker.skip_walk_into_current_object();
            }
            if !obj.is_array() {
                non_array_objects += 1;
            }
        }
        // 2 objects from child array should be skipped.
        assert_eq!(non_array_objects, 2);
    }

    #[test]
    fn object_walker_test_dictionary_key() {
        let dict = Dictionary::new();
        dict.set_for("1", Null::new());
        dict.set_for("2", Null::new());
        dict.set_for("3", Null::new());
        dict.set_for("4", Null::new());
        dict.set_for("5", Null::new());

        let root: Object = (&dict).into();
        let mut walker = ObjectWalker::new(root.clone());
        while let Some(obj) = walker.get_next() {
            if root.ptr_eq(&obj) {
                // Ignore root dictinary object
                continue;
            }
            // Test that, dictionary key is correct.
            assert!(
                walker
                    .get_parent()
                    .unwrap()
                    .as_dictionary()
                    .unwrap()
                    .get_object_for(walker.dictionary_key())
                    .unwrap()
                    .ptr_eq(&obj)
            );
        }
    }
}
