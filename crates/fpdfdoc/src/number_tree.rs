// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_numbertree.cpp, cpdf_numbertree.h

//! Number trees.

use std::rc::Rc;

use parser::{Dictionary, Object};

/// How deep a number tree is followed. Not in PDFium, which follows /Kids
/// without a limit and overflows its stack on a tree that contains itself;
/// the limit is that of its name trees (`kNameTreeMaxRecursion`).
const NUMBER_TREE_MAX_RECURSION: i32 = 32;

/// `FindNumberNode`
fn find_number_node(node_dict: &Dictionary, num: i32, level: i32) -> Option<Object> {
    if level > NUMBER_TREE_MAX_RECURSION {
        return None;
    }
    let limits_array = node_dict.get_array_for("Limits");
    if let Some(limits_array) = &limits_array
        && (num < limits_array.get_integer_at(0) || num > limits_array.get_integer_at(1))
    {
        return None;
    }
    if let Some(numbers_array) = node_dict.get_array_for("Nums") {
        for i in 0..numbers_array.size() / 2 {
            let index = numbers_array.get_integer_at(i * 2);
            if num == index {
                return numbers_array.get_direct_object_at(i * 2 + 1);
            }
            if index > num {
                break;
            }
        }
        return None;
    }

    let kids_array = node_dict.get_array_for("Kids")?;
    for i in 0..kids_array.size() {
        let Some(kid_dict) = kids_array.get_dict_at(i) else {
            continue;
        };
        let result = find_number_node(&kid_dict, num, level + 1);
        if result.is_some() {
            return result;
        }
    }
    None
}

/// `FindLowerBound`
fn find_lower_bound(node_dict: &Dictionary, num: i32, level: i32) -> Option<KeyValue> {
    if level > NUMBER_TREE_MAX_RECURSION {
        return None;
    }
    if let Some(limits_array) = node_dict.get_array_for("Limits") {
        if num < limits_array.get_integer_at(0) {
            return None;
        }
        let max_value = limits_array.get_integer_at(1);
        if num >= max_value {
            return Some(KeyValue {
                key: max_value,
                value: find_number_node(node_dict, max_value, level),
            });
        }
    }

    if let Some(numbers_array) = node_dict.get_array_for("Nums") {
        for i in (1..=numbers_array.size() / 2).rev() {
            let key_index = (i - 1) * 2;
            let key = numbers_array.get_integer_at(key_index);
            if num >= key {
                let value_index = key_index + 1;
                return Some(KeyValue {
                    key,
                    value: numbers_array.get_direct_object_at(value_index),
                });
            }
        }
        return None;
    }

    let kids_array = node_dict.get_array_for("Kids")?;
    for i in (1..=kids_array.size()).rev() {
        let Some(kid_dict) = kids_array.get_dict_at(i - 1) else {
            continue;
        };
        let result = find_lower_bound(&kid_dict, num, level + 1);
        if result.is_some() {
            return result;
        }
    }
    None
}

/// `CPDF_NumberTree::KeyValue`: a key of a number tree and its value, which
/// is missing when the tree promises a key that it does not have.
#[derive(Debug, Clone)]
pub struct KeyValue {
    pub key: i32,
    pub value: Option<Object>,
}

/// `CPDF_NumberTree`: a number tree that allows for sub-linear lookups of
/// tree nodes. See ISO 32000-1:2008 spec, section 7.9.7.
#[derive(Debug, Clone)]
pub struct NumberTree {
    root: Rc<Dictionary>,
}

impl NumberTree {
    /// `CPDF_NumberTree(RetainPtr<const CPDF_Dictionary> root)`
    pub fn new(root: Rc<Dictionary>) -> Self {
        NumberTree { root }
    }

    /// `CPDF_NumberTree::LookupValue`: finds the object in the number tree
    /// whose key is `num`. `None` if there is no `num` key in the tree.
    pub fn lookup_value(&self, num: i32) -> Option<Object> {
        find_number_node(&self.root, num, 0)
    }

    /// `CPDF_NumberTree::GetLowerBound`: finds the object in the number tree
    /// with the largest key, such that `num` >= key. Returns the key/value
    /// pair if such a key exists.
    ///
    /// Note that this is similar to, but not exactly the same as
    /// `std::lower_bound()`.
    pub fn get_lower_bound(&self, num: i32) -> Option<KeyValue> {
        find_lower_bound(&self.root, num, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parser::{Array, Number};

    fn leaf(pairs: &[(i32, i32)], limits: Option<(i32, i32)>) -> Rc<Dictionary> {
        let node = Dictionary::new();
        let nums = Array::new();
        for &(key, value) in pairs {
            nums.append(Number::new_int(key));
            nums.append(Number::new_int(value));
        }
        node.set_for("Nums", nums);
        if let Some((least, greatest)) = limits {
            let array = Array::new();
            array.append(Number::new_int(least));
            array.append(Number::new_int(greatest));
            node.set_for("Limits", array);
        }
        node
    }

    #[test]
    fn lookup_value_and_lower_bound() {
        let root = Dictionary::new();
        let kids = Array::new();
        kids.append(leaf(&[(0, 10), (5, 15)], Some((0, 5))));
        kids.append(leaf(&[(8, 18), (20, 30)], Some((8, 20))));
        root.set_for("Kids", kids);
        let tree = NumberTree::new(root);

        assert_eq!(tree.lookup_value(5).map(|v| v.get_integer()), Some(15));
        assert_eq!(tree.lookup_value(8).map(|v| v.get_integer()), Some(18));
        assert!(tree.lookup_value(6).is_none());
        assert!(tree.lookup_value(21).is_none());

        assert!(tree.get_lower_bound(-1).is_none());
        let bound = tree.get_lower_bound(4).unwrap();
        assert_eq!((bound.key, bound.value.unwrap().get_integer()), (0, 10));
        // Between the two leaves: the greatest key of the first.
        let bound = tree.get_lower_bound(7).unwrap();
        assert_eq!((bound.key, bound.value.unwrap().get_integer()), (5, 15));
        let bound = tree.get_lower_bound(19).unwrap();
        assert_eq!((bound.key, bound.value.unwrap().get_integer()), (8, 18));
        let bound = tree.get_lower_bound(1000).unwrap();
        assert_eq!((bound.key, bound.value.unwrap().get_integer()), (20, 30));
    }

    #[test]
    fn limits_that_promise_a_missing_key() {
        let tree = NumberTree::new(leaf(&[(0, 10)], Some((0, 7))));
        let bound = tree.get_lower_bound(9).unwrap();
        assert_eq!(bound.key, 7);
        assert!(bound.value.is_none());
    }

    #[test]
    fn tree_that_contains_itself() {
        let holder = parser::IndirectObjectHolder::new();
        let root = Dictionary::new();
        let objnum = holder.add_indirect_object(&root);
        let kids = Array::new();
        kids.append(parser::Reference::new(Some(&holder), objnum));
        root.set_for("Kids", kids);
        let tree = NumberTree::new(root);
        assert!(tree.lookup_value(3).is_none());
        assert!(tree.get_lower_bound(3).is_none());
    }
}
