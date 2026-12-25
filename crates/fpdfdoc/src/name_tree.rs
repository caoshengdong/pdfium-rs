// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_nametree.cpp, cpdf_nametree.h

//! Name trees, and the named destinations of a document.

use std::collections::HashSet;
use std::rc::Rc;

use fxcrt::ByteString;
use parser::decode::pdf_decode_text;
use parser::{Array, Dictionary, Document, Object, PdfString, Reference, to_array, to_dictionary};

/// `kNameTreeMaxRecursion`
const NAME_TREE_MAX_RECURSION: i32 = 32;

/// `pdfium::catalog::kNames`
const CATALOG_NAMES: &str = "Names";
/// `pdfium::catalog::kDests`
const CATALOG_DESTS: &str = "Dests";

/// `NodeToInsert`: the node where a new name should be inserted at `index`.
struct NodeToInsert {
    names: Option<Rc<Array>>,
    index: i32,
}

/// `GetNodeLimits`. A /Limits array that is too short is filled up, and one
/// whose limits are in the wrong order is put right, in the document.
fn get_node_limits(limits: &Array) -> (String, String) {
    while limits.size() < 2 {
        limits.append(PdfString::new(ByteString::new()));
    }
    let (Some(obj0), Some(obj1)) = (limits.get_object_at(0), limits.get_object_at(1)) else {
        return (String::new(), String::new());
    };
    let mut left = obj0.get_unicode_text();
    let mut right = obj1.get_unicode_text();

    // If the lower limit is greater than the upper limit, swap them.
    if left > right {
        std::mem::swap(&mut left, &mut right);
        limits.set_at(0, obj1);
        limits.set_at(1, obj0);
    }
    (left, right)
}

/// `TrimNodeLimits`
fn trim_node_limits(limits: &Array) {
    while limits.size() > 2 {
        limits.remove_at(limits.size() - 1);
    }
}

/// `GetNodeAncestorsLimitsInternal`: get the limit arrays that leaf array
/// `find` is under in the tree with root `node`. `limits` will hold all the
/// limit arrays from the leaf up to before the root. Return true if
/// successful.
fn get_node_ancestors_limits_internal(
    node: &Dictionary,
    find: &Rc<Array>,
    level: i32,
    limits: &mut Vec<Option<Rc<Array>>>,
) -> bool {
    if level > NAME_TREE_MAX_RECURSION {
        return false;
    }

    if node
        .get_array_for("Names")
        .is_some_and(|names| Rc::ptr_eq(&names, find))
    {
        limits.push(node.get_array_for("Limits"));
        return true;
    }

    let Some(kids) = node.get_array_for("Kids") else {
        return false;
    };

    for i in 0..kids.size() {
        let Some(kid) = kids.get_dict_at(i) else {
            continue;
        };

        if get_node_ancestors_limits_internal(&kid, find, level + 1, limits) {
            limits.push(node.get_array_for("Limits"));
            return true;
        }
    }
    false
}

/// `GetNodeAncestorsLimits`: wrapper for
/// [`get_node_ancestors_limits_internal`] so callers do not need to know
/// about the details.
fn get_node_ancestors_limits(node: &Dictionary, find: &Rc<Array>) -> Vec<Option<Rc<Array>>> {
    let mut results = Vec::new();
    get_node_ancestors_limits_internal(node, find, 0, &mut results);
    results
}

/// `UpdateNodesAndLimitsUponDeletion`: upon the deletion of `name` from leaf
/// array `find`, update the ancestors of `find`. Specifically, the limits of
/// `find`'s ancestors will be updated if needed, and any ancestors that are
/// now empty will be removed.
fn update_nodes_and_limits_upon_deletion(
    node: &Dictionary,
    find: &Rc<Array>,
    name: &str,
    level: i32,
) -> bool {
    if level > NAME_TREE_MAX_RECURSION {
        return false;
    }

    let limits = node.get_array_for("Limits");
    let mut left = String::new();
    let mut right = String::new();
    if let Some(limits) = &limits {
        trim_node_limits(limits);
        (left, right) = get_node_limits(limits);
    }

    if let Some(names) = node.get_array_for("Names") {
        if !Rc::ptr_eq(&names, find) {
            return false;
        }
        let Some(limits) = limits.filter(|_| !names.is_empty()) else {
            return true;
        };
        if left != name && right != name {
            return true;
        }

        // Since `name` defines `node`'s limits, we need to loop through the
        // names to find the new lower and upper limits.
        let mut new_left = right;
        let mut new_right = left;
        for i in 0..names.size() / 2 {
            let ws_name = names.get_unicode_text_at(i * 2);
            if ws_name < new_left {
                new_left = ws_name.clone();
            }
            if ws_name > new_right {
                new_right = ws_name;
            }
        }
        limits.set_at(0, PdfString::from_wide(&new_left));
        limits.set_at(1, PdfString::from_wide(&new_right));
        return true;
    }

    let Some(kids) = node.get_array_for("Kids") else {
        return false;
    };

    // Loop through the kids to find the leaf array `find`.
    for i in 0..kids.size() {
        let Some(kid) = kids.get_dict_at(i) else {
            continue;
        };
        if !update_nodes_and_limits_upon_deletion(&kid, find, name, level + 1) {
            continue;
        }
        // Remove this child node if it's empty. PDFium takes it that /Names
        // and /Kids are arrays where the keys exist; another object is not
        // an empty array here.
        let is_empty_array = |key: &str| {
            kid.key_exist(key) && kid.get_array_for(key).is_some_and(|array| array.is_empty())
        };
        if is_empty_array("Names") || is_empty_array("Kids") {
            kids.remove_at(i);
        }
        let Some(limits) = limits.filter(|_| !kids.is_empty()) else {
            return true;
        };
        if left != name && right != name {
            return true;
        }

        // Since `name` defines `node`'s limits, we need to loop through the
        // kids to find the new lower and upper limits.
        let mut new_left = right;
        let mut new_right = left;
        for j in 0..kids.size() {
            // PDFium takes it that every kid has a /Limits array; a kid
            // without one is passed over here.
            let Some(kid_limits) = kids
                .get_dict_at(j)
                .and_then(|kid| kid.get_array_for("Limits"))
            else {
                continue;
            };
            if kid_limits.get_unicode_text_at(0) < new_left {
                new_left = kid_limits.get_unicode_text_at(0);
            }
            if kid_limits.get_unicode_text_at(1) > new_right {
                new_right = kid_limits.get_unicode_text_at(1);
            }
        }
        limits.set_at(0, PdfString::from_wide(&new_left));
        limits.set_at(1, PdfString::from_wide(&new_right));
        return true;
    }
    false
}

/// `IsTraversedObject`: whether the indirect object with this number was
/// seen before. An object that is not indirect has not been.
fn is_traversed_object(obj_num: u32, seen_obj_nums: &mut HashSet<u32>) -> bool {
    if obj_num == 0 {
        return false;
    }

    let inserted = seen_obj_nums.insert(obj_num);
    !inserted
}

/// `IsArrayWithTraversedObject`
fn is_array_with_traversed_object(array: &Array, seen_obj_nums: &mut HashSet<u32>) -> bool {
    if is_traversed_object(array.get_obj_num(), seen_obj_nums) {
        return true;
    }
    array
        .objects()
        .iter()
        .any(|item| is_traversed_object(item.get_obj_num(), seen_obj_nums))
}

/// `SearchNameNodeByNameInternal`: search for `name` in the tree with root
/// `node`. If successful, return the value that `name` points to; `index`
/// will be the index of `name`. If `node_to_insert` is given, then on a
/// successful search, it will contain the leaf array where `name` is found
/// in at the provided index, or on failure, the array that `name` should be
/// inserted in at the provided index.
fn search_name_node_by_name_internal(
    node: &Dictionary,
    name: &str,
    level: i32,
    index: &mut usize,
    mut node_to_insert: Option<&mut NodeToInsert>,
    seen_obj_nums: &mut HashSet<u32>,
) -> Option<Object> {
    if level > NAME_TREE_MAX_RECURSION {
        return None;
    }

    let mut limits = node.get_array_for("Limits");
    let mut names = node.get_array_for("Names");
    if names
        .as_ref()
        .is_some_and(|names| is_array_with_traversed_object(names, seen_obj_nums))
    {
        names = None;
    }
    if limits
        .as_ref()
        .is_some_and(|limits| is_array_with_traversed_object(limits, seen_obj_nums))
    {
        limits = None;
    }

    if let Some(limits) = &limits {
        // When lookup-only: do not truncate the /Limits array.
        if node_to_insert.is_some() {
            trim_node_limits(limits);
        }
        let (left, right) = get_node_limits(limits);
        // Skip this node if the name to look for is smaller than its lower
        // limit.
        if name < left.as_str() {
            return None;
        }

        if name > right.as_str() {
            // If only trying to find the name node, and not where the name
            // should be added, skip this node.
            let node_to_insert = node_to_insert.as_deref_mut()?;

            // If the node itself is a leaf node, set `names` as the array
            // `name` should be added to.
            if let Some(names) = &names {
                node_to_insert.names = Some(Rc::clone(names));
                // `fxcrt::CollectionSize<int32_t>(*pNames) / 2 - 1`
                node_to_insert.index = (names.size() / 2) as i32 - 1;
                return None;
            }
        }
    }

    // If the node is a leaf node, look for the name in its names array.
    if let Some(names) = &names {
        let count = names.size() / 2;
        for i in 0..count {
            let value = names.get_unicode_text_at(i * 2);
            let compare = value.as_str().cmp(name);
            if compare.is_gt() {
                break;
            }
            if let Some(node_to_insert) = node_to_insert.as_deref_mut() {
                node_to_insert.names = Some(Rc::clone(names));
                node_to_insert.index = i as i32;
            }
            if compare.is_lt() {
                continue;
            }

            *index += i;
            return names.get_direct_object_at(i * 2 + 1);
        }
        *index += count;
        return None;
    }

    // Search through the node's children.
    let kids = node.get_array_for("Kids")?;
    if is_traversed_object(kids.get_obj_num(), seen_obj_nums) {
        return None;
    }

    for i in 0..kids.size() {
        let Some(kid) = kids.get_dict_at(i) else {
            continue;
        };
        if is_traversed_object(kid.get_obj_num(), seen_obj_nums) {
            continue;
        }

        let found = search_name_node_by_name_internal(
            &kid,
            name,
            level + 1,
            index,
            node_to_insert.as_deref_mut(),
            seen_obj_nums,
        );
        if found.is_some() {
            return found;
        }
    }
    None
}

/// `SearchNameNodeByName`: wrapper for
/// [`search_name_node_by_name_internal`] so callers do not need to know
/// about the details.
fn search_name_node_by_name(
    node: &Dictionary,
    name: &str,
    node_to_insert: Option<&mut NodeToInsert>,
) -> Option<Object> {
    let mut index = 0;
    let mut seen_obj_nums = HashSet::new();
    search_name_node_by_name_internal(
        node,
        name,
        0,
        &mut index,
        node_to_insert,
        &mut seen_obj_nums,
    )
}

/// `IndexSearchResult`
struct IndexSearchResult {
    /// For the n-th object in a tree, the key and value.
    key: String,
    value: Object,
    /// The leaf node that holds `key` and `value`.
    container: Rc<Array>,
    /// The index for `key` in `container`. Must be even.
    index: usize,
}

/// `SearchNameNodeByIndexInternal`: find the `target_pair_index` node in the
/// tree with root `node`. `level` tracks the recursion level and
/// `cur_pair_index` tracks the progress towards `target_pair_index`.
fn search_name_node_by_index_internal(
    node: &Dictionary,
    target_pair_index: usize,
    level: i32,
    cur_pair_index: &mut usize,
) -> Option<IndexSearchResult> {
    if level > NAME_TREE_MAX_RECURSION {
        return None;
    }

    if let Some(names) = node.get_array_for("Names") {
        let count = names.size() / 2;
        if target_pair_index >= *cur_pair_index + count {
            *cur_pair_index += count;
            return None;
        }

        let index = 2 * (target_pair_index - *cur_pair_index);
        let value = names.get_direct_object_at(index + 1)?;
        return Some(IndexSearchResult {
            key: names.get_unicode_text_at(index),
            value,
            container: names,
            index,
        });
    }

    let kids = node.get_array_for("Kids")?;
    for i in 0..kids.size() {
        let Some(kid) = kids.get_dict_at(i) else {
            continue;
        };
        let result =
            search_name_node_by_index_internal(&kid, target_pair_index, level + 1, cur_pair_index);
        if result.is_some() {
            return result;
        }
    }
    None
}

/// `SearchNameNodeByIndex`: wrapper for
/// [`search_name_node_by_index_internal`] so callers do not need to know
/// about the details.
fn search_name_node_by_index(
    node: &Dictionary,
    target_pair_index: usize,
) -> Option<IndexSearchResult> {
    let mut cur_pair_index = 0;
    search_name_node_by_index_internal(node, target_pair_index, 0, &mut cur_pair_index)
}

/// `CountNamesInternal`: get the total number of key-value pairs in the tree
/// with root `node`.
fn count_names_internal(node: &Rc<Dictionary>, level: i32, seen: &mut HashSet<usize>) -> usize {
    if level > NAME_TREE_MAX_RECURSION {
        return 0;
    }

    let inserted = seen.insert(Rc::as_ptr(node) as usize);
    if !inserted {
        return 0;
    }

    if let Some(names) = node.get_array_for("Names") {
        return names.size() / 2;
    }

    let Some(kids) = node.get_array_for("Kids") else {
        return 0;
    };

    let mut count = 0usize;
    for i in 0..kids.size() {
        let Some(kid) = kids.get_dict_at(i) else {
            continue;
        };

        count = count.saturating_add(count_names_internal(&kid, level + 1, seen));
    }
    count
}

/// `GetNamedDestFromObject`
fn get_named_dest_from_object(obj: Option<Object>) -> Option<Rc<Array>> {
    if let Some(array) = to_array(obj.clone()) {
        return Some(array);
    }
    to_dictionary(obj)?.get_array_for("D")
}

/// `LookupOldStyleNamedDest`
fn lookup_old_style_named_dest(doc: &Document, name: &ByteString) -> Option<Rc<Array>> {
    let dests = doc.get_root()?.get_dict_for(CATALOG_DESTS)?;
    get_named_dest_from_object(dests.get_direct_object_for(name))
}

/// `CPDF_NameTree`: a name tree, given by its root.
///
/// Looking a name up can change the tree: PDFium repairs /Limits arrays
/// that are too short or in the wrong order as it reads them.
#[derive(Debug, Clone)]
pub struct NameTree {
    root: Rc<Dictionary>,
}

impl NameTree {
    /// `CPDF_NameTree::Create`: the name tree `category` of the document's
    /// /Names dictionary, if the document has one.
    pub fn create(doc: &Document, category: &[u8]) -> Option<NameTree> {
        let root = doc.get_root()?;
        let names = root.get_dict_for(CATALOG_NAMES)?;
        let category = names.get_dict_for(category)?;
        Some(NameTree { root: category })
    }

    /// `CPDF_NameTree::CreateWithRootNameArray`: if necessary, create
    /// missing Names dictionary in `doc`, and/or missing Names array in the
    /// dictionary that corresponds to `category`. `None` on failure.
    pub fn create_with_root_name_array(doc: &Document, category: &[u8]) -> Option<NameTree> {
        let root = doc.get_root()?;

        // Retrieve the document's Names dictionary; create it if missing.
        let names = match root.get_dict_for(CATALOG_NAMES) {
            Some(names) => names,
            None => {
                let names = Dictionary::new();
                let objnum = doc.add_indirect_object(&names);
                root.set_for(CATALOG_NAMES, Reference::new(Some(doc.holder()), objnum));
                names
            }
        };

        // Create the `category` dictionary if missing.
        let category_dict = match names.get_dict_for(category) {
            Some(category_dict) => category_dict,
            None => {
                let category_dict = Dictionary::new();
                let objnum = doc.add_indirect_object(&category_dict);
                category_dict.set_for("Names", Array::new());
                names.set_for(category, Reference::new(Some(doc.holder()), objnum));
                category_dict
            }
        };

        Some(NameTree {
            root: category_dict,
        })
    }

    /// `CPDF_NameTree::CreateForTesting`
    pub fn create_for_testing(root: Rc<Dictionary>) -> NameTree {
        NameTree { root }
    }

    /// `CPDF_NameTree::LookupNamedDest`: the destination with this name, in
    /// the name tree /Names /Dests or, failing that, in the /Dests
    /// dictionary of PDF 1.1.
    pub fn lookup_named_dest(doc: &Document, name: &ByteString) -> Option<Rc<Array>> {
        let mut dest_array = None;
        if let Some(name_tree) = Self::create(doc, b"Dests") {
            dest_array = name_tree.lookup_new_style_named_dest(name);
        }
        if dest_array.is_none() {
            dest_array = lookup_old_style_named_dest(doc, name);
        }
        dest_array
    }

    /// `CPDF_NameTree::GetCount`: the number of names in the tree.
    pub fn get_count(&self) -> usize {
        let mut seen = HashSet::new();
        count_names_internal(&self.root, 0, &mut seen)
    }

    /// `CPDF_NameTree::AddValueAndName`: adds `obj` under `name`. Fails if
    /// the tree has the name already.
    pub fn add_value_and_name(&self, obj: impl Into<Object>, name: &str) -> bool {
        let mut node_to_insert = NodeToInsert {
            names: None,
            index: -1,
        };
        // Handle the corner case where the root node is empty. i.e. No kids
        // and no names. In which case, just insert into it and skip all the
        // searches.
        let names = self.root.get_array_for(CATALOG_NAMES);
        if let Some(names) = names
            && names.is_empty()
            && self.root.get_array_for("Kids").is_none()
        {
            node_to_insert.names = Some(names);
        }

        // Fail if the tree already contains this name or if the tree is too
        // deep.
        if node_to_insert.names.is_none()
            && search_name_node_by_name(&self.root, name, Some(&mut node_to_insert)).is_some()
        {
            return false;
        }

        // If the returned `node_to_insert.names` is `None`, then `name` is
        // smaller than all existing entries in the tree, and we did not find
        // a leaf array to place `name` into. We instead will find the
        // leftmost leaf array in which to place `name` and `obj`.
        let names = match node_to_insert.names {
            Some(names) => names,
            None => {
                let Some(result) = search_name_node_by_index(&self.root, 0) else {
                    // Give up if that fails too.
                    return false;
                };
                result.container
            }
        };

        // Insert the name and the object into the leaf array found. Note
        // that the insertion position is right after the key-value pair
        // returned by `index`.
        let name_index = ((node_to_insert.index + 1) * 2) as usize;
        let value_index = name_index + 1;
        names.insert_at(name_index, PdfString::from_wide(name));
        names.insert_at(value_index, obj);

        // Expand the limits that the newly added name is under, if the name
        // falls outside of the limits of its leaf array or any arrays above
        // it.
        let all_limits = get_node_ancestors_limits(&self.root, &names);
        for limits in all_limits.into_iter().flatten() {
            if name < limits.get_unicode_text_at(0).as_str() {
                limits.set_at(0, PdfString::from_wide(name));
            }
            if name > limits.get_unicode_text_at(1).as_str() {
                limits.set_at(1, PdfString::from_wide(name));
            }
        }
        true
    }

    /// `CPDF_NameTree::DeleteValueAndName`: removes the name with this
    /// index, counted over the whole tree, and its value.
    pub fn delete_value_and_name(&self, index: usize) -> bool {
        let Some(result) = search_name_node_by_index(&self.root, index) else {
            // Fail if the tree does not contain `index`.
            return false;
        };

        // Remove the name and the object from the leaf array `find`.
        let find = result.container;
        find.remove_at(result.index + 1);
        find.remove_at(result.index);

        // Delete empty nodes and update the limits of `find`'s ancestors as
        // needed.
        update_nodes_and_limits_upon_deletion(&self.root, &find, &result.key, 0);
        true
    }

    /// `CPDF_NameTree::LookupValueAndName`: the value with this index,
    /// counted over the whole tree, and its name.
    pub fn lookup_value_and_name(&self, index: usize) -> Option<(Object, String)> {
        let result = search_name_node_by_index(&self.root, index)?;
        Some((result.value, result.key))
    }

    /// `CPDF_NameTree::LookupValue`: the value of a name.
    pub fn lookup_value(&self, name: &str) -> Option<Object> {
        search_name_node_by_name(&self.root, name, None)
    }

    /// `CPDF_NameTree::GetRootForTesting`
    pub fn get_root_for_testing(&self) -> &Rc<Dictionary> {
        &self.root
    }

    /// `CPDF_NameTree::LookupNewStyleNamedDest`
    fn lookup_new_style_named_dest(&self, name: &ByteString) -> Option<Rc<Array>> {
        get_named_dest_from_object(self.lookup_value(&pdf_decode_text(name.as_bytes())))
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfdoc/cpdf_nametree_unittest.cpp

    use super::*;
    use parser::{Number, to_number};

    fn add_name_key_value(names: &Array, key: &str, value: i32) {
        names.append(PdfString::new(key.into()));
        names.append(Number::new_int(value));
    }

    fn check_name_key_value(names: Option<Rc<Array>>, pair_index: usize, key: &str, value: i32) {
        let names = names.expect("names");
        assert_eq!(names.get_byte_string_at(pair_index * 2), key);
        assert_eq!(names.get_integer_at(pair_index * 2 + 1), value);
    }

    fn add_limits_array(node: &Dictionary, least: &str, greatest: &str) {
        let limits = Array::new();
        limits.append(PdfString::new(least.into()));
        limits.append(PdfString::new(greatest.into()));
        node.set_for("Limits", limits);
    }

    fn check_limits_array(node: &Dictionary, least: &str, greatest: &str) {
        let limits = node.get_array_for("Limits").expect("limits");
        // Sorted, but not always truncated.
        assert!(limits.size() >= 2);
        let left = limits.get_string_at(0).expect("left");
        let right = limits.get_string_at(1).expect("right");
        assert_eq!(left.get_string(), least);
        assert_eq!(right.get_string(), greatest);
    }

    /// `SetNewFor<CPDF_Array>` and `AppendNew<CPDF_Dictionary>`.
    fn new_array_for(dict: &Dictionary, key: &str) -> Rc<Array> {
        let array = Array::new();
        dict.set_for(key, &array);
        array
    }

    fn append_new_dict(array: &Array) -> Rc<Dictionary> {
        let dict = Dictionary::new();
        array.append(&dict);
        dict
    }

    fn fill_name_tree_dict(root_dict: &Dictionary) {
        let root_kids = new_array_for(root_dict, "Kids");
        let kid1 = append_new_dict(&root_kids);

        // Make the lower and upper limit out of order on purpose.
        add_limits_array(&kid1, "9.txt", "1.txt");
        let kids1_kids = new_array_for(&kid1, "Kids");
        let grand_kid2 = append_new_dict(&kids1_kids);
        let grand_kid3 = append_new_dict(&kids1_kids);

        add_limits_array(&grand_kid2, "1.txt", "5.txt");
        let grand_kid2_kids = new_array_for(&grand_kid2, "Kids");
        let great_grand_kid4 = append_new_dict(&grand_kid2_kids);
        let great_grand_kid5 = append_new_dict(&grand_kid2_kids);

        add_limits_array(&grand_kid3, "9.txt", "9.txt");
        let names = new_array_for(&grand_kid3, "Names");
        add_name_key_value(&names, "9.txt", 999);

        // Make the lower and upper limit out of order on purpose.
        add_limits_array(&great_grand_kid4, "2.txt", "1.txt");
        let names = new_array_for(&great_grand_kid4, "Names");
        add_name_key_value(&names, "1.txt", 111);
        add_name_key_value(&names, "2.txt", 222);

        add_limits_array(&great_grand_kid5, "3.txt", "5.txt");
        let names = new_array_for(&great_grand_kid5, "Names");
        add_name_key_value(&names, "3.txt", 333);
        add_name_key_value(&names, "5.txt", 555);
    }

    fn lookup_integer(name_tree: &NameTree, name: &str) -> Option<i32> {
        name_tree
            .lookup_value(name)
            .map(|value| value.get_integer())
    }

    #[test]
    fn cpdf_name_tree_test_get_unicode_name_with_bom() {
        // Set up the root dictionary with a Names array.
        let root_dict = Dictionary::new();
        let names = new_array_for(&root_dict, "Names");

        // Add the key "1" (with BOM) and value 100 into the array.
        const DATA: [u8; 4] = [0xFE, 0xFF, 0x00, 0x31];
        names.append(PdfString::from_hex_data(&DATA));
        names.append(Number::new_int(100));

        // Check that the key is as expected.
        let name_tree = NameTree::create_for_testing(Rc::clone(&root_dict));
        let (_, stored_name) = name_tree.lookup_value_and_name(0).unwrap();
        assert_eq!(stored_name, "1");

        // Check that the correct value object can be obtained by looking up
        // "1".
        let number = to_number(name_tree.lookup_value("1")).expect("number");
        assert_eq!(number.get_integer(), 100);
    }

    #[test]
    fn cpdf_name_tree_test_get_from_tree_with_limits_array_with_4_items() {
        let root_dict = Dictionary::new();
        fill_name_tree_dict(&root_dict);
        let kid1 = root_dict
            .get_array_for("Kids")
            .unwrap()
            .get_dict_at(0)
            .unwrap();

        // GrandKid2 is an intermediate node.
        let grand_kid2 = kid1.get_array_for("Kids").unwrap().get_dict_at(0).unwrap();
        let grand_kid2_limits = grand_kid2.get_array_for("Limits").unwrap();
        assert_eq!(grand_kid2_limits.size(), 2);
        grand_kid2_limits.append(Number::new_int(5));
        grand_kid2_limits.append(Number::new_int(6));
        assert_eq!(grand_kid2_limits.size(), 4);

        // GrandKid3 is a leaf node.
        let grand_kid3 = kid1.get_array_for("Kids").unwrap().get_dict_at(1).unwrap();
        let grand_kid3_limits = grand_kid3.get_array_for("Limits").unwrap();
        assert_eq!(grand_kid3_limits.size(), 2);
        grand_kid3_limits.append(Number::new_int(5));
        grand_kid3_limits.append(Number::new_int(6));
        assert_eq!(grand_kid3_limits.size(), 4);

        let name_tree = NameTree::create_for_testing(Rc::clone(&root_dict));

        // 1. Lookup-only on leaf node: should NOT trim limits.
        let number = to_number(name_tree.lookup_value("9.txt")).expect("number");
        assert_eq!(number.get_integer(), 999);
        assert_eq!(grand_kid3_limits.size(), 4);

        // 2. Lookup-only on intermediate node: should NOT trim limits.
        let number = to_number(name_tree.lookup_value("2.txt")).expect("number");
        assert_eq!(number.get_integer(), 222);
        assert_eq!(grand_kid2_limits.size(), 4);

        // 3. Insertion: should trim traversed intermediate node limits to 2,
        // and also leaf node limits to 2 (because it is visited during
        // search).
        assert!(name_tree.add_value_and_name(Number::new_int(150), "1a.txt"));
        assert_eq!(grand_kid2_limits.size(), 2);
        assert_eq!(grand_kid3_limits.size(), 2);
    }

    #[test]
    fn cpdf_name_tree_test_add_into_names() {
        // Set up a name tree with a single Names array.
        let root_dict = Dictionary::new();
        let names = new_array_for(&root_dict, "Names");
        add_name_key_value(&names, "2.txt", 222);
        add_name_key_value(&names, "7.txt", 777);

        let name_tree = NameTree::create_for_testing(Rc::clone(&root_dict));

        // Insert a name that already exists in the names array.
        assert!(!name_tree.add_value_and_name(Number::new_int(111), "2.txt"));

        // Insert in the beginning of the names array.
        assert!(name_tree.add_value_and_name(Number::new_int(111), "1.txt"));

        // Insert in the middle of the names array.
        assert!(name_tree.add_value_and_name(Number::new_int(555), "5.txt"));

        // Insert at the end of the names array.
        assert!(name_tree.add_value_and_name(Number::new_int(999), "9.txt"));

        // Check that the names array has the expected key-value pairs.
        check_name_key_value(Some(Rc::clone(&names)), 0, "1.txt", 111);
        check_name_key_value(Some(Rc::clone(&names)), 1, "2.txt", 222);
        check_name_key_value(Some(Rc::clone(&names)), 2, "5.txt", 555);
        check_name_key_value(Some(Rc::clone(&names)), 3, "7.txt", 777);
        check_name_key_value(Some(Rc::clone(&names)), 4, "9.txt", 999);
    }

    #[test]
    fn cpdf_name_tree_test_add_into_empty_names() {
        // Set up a name tree with an empty Names array.
        let root_dict = Dictionary::new();
        let names = new_array_for(&root_dict, "Names");

        let name_tree = NameTree::create_for_testing(Rc::clone(&root_dict));

        // Insert a name should work.
        assert!(name_tree.add_value_and_name(Number::new_int(111), "2.txt"));

        // Insert a name that already exists in the names array.
        assert!(!name_tree.add_value_and_name(Number::new_int(111), "2.txt"));

        // Insert in the beginning of the names array.
        assert!(name_tree.add_value_and_name(Number::new_int(111), "1.txt"));

        // Insert in the middle of the names array.
        assert!(name_tree.add_value_and_name(Number::new_int(555), "5.txt"));

        // Insert at the end of the names array.
        assert!(name_tree.add_value_and_name(Number::new_int(999), "9.txt"));

        // Check that the names array has the expected key-value pairs.
        check_name_key_value(Some(Rc::clone(&names)), 0, "1.txt", 111);
        check_name_key_value(Some(Rc::clone(&names)), 1, "2.txt", 111);
        check_name_key_value(Some(Rc::clone(&names)), 2, "5.txt", 555);
        check_name_key_value(Some(Rc::clone(&names)), 3, "9.txt", 999);
    }

    #[test]
    fn cpdf_name_tree_test_add_into_kids() {
        let root_dict = Dictionary::new();
        fill_name_tree_dict(&root_dict);
        let name_tree = NameTree::create_for_testing(Rc::clone(&root_dict));

        // Check that adding an existing name would fail.
        assert!(!name_tree.add_value_and_name(Number::new_int(444), "9.txt"));

        // Add a name within the limits of a leaf node.
        assert!(name_tree.add_value_and_name(Number::new_int(444), "4.txt"));
        assert_eq!(lookup_integer(&name_tree, "4.txt"), Some(444));

        // Add a name that requires changing the limits of two bottom levels.
        assert!(name_tree.add_value_and_name(Number::new_int(666), "6.txt"));
        assert_eq!(lookup_integer(&name_tree, "6.txt"), Some(666));

        // Add a name that requires changing the limits of two top levels.
        assert!(name_tree.add_value_and_name(Number::new_int(99), "99.txt"));
        assert_eq!(lookup_integer(&name_tree, "99.txt"), Some(99));

        // Add a name that requires changing the lower limit of all levels.
        assert!(name_tree.add_value_and_name(Number::new_int(-5), "0.txt"));
        assert_eq!(lookup_integer(&name_tree, "0.txt"), Some(-5));

        // Check that the node on the first level has the expected limits.
        let kid1 = name_tree
            .get_root_for_testing()
            .get_array_for("Kids")
            .unwrap()
            .get_dict_at(0)
            .expect("kid1");
        check_limits_array(&kid1, "0.txt", "99.txt");

        // Check that the nodes on the second level has the expected limits
        // and names.
        let grand_kid2 = kid1
            .get_array_for("Kids")
            .unwrap()
            .get_dict_at(0)
            .expect("grand kid 2");
        check_limits_array(&grand_kid2, "0.txt", "6.txt");

        let grand_kid3 = kid1
            .get_array_for("Kids")
            .unwrap()
            .get_dict_at(1)
            .expect("grand kid 3");
        check_limits_array(&grand_kid3, "9.txt", "99.txt");
        let names = grand_kid3.get_array_for("Names");
        check_name_key_value(names.clone(), 0, "9.txt", 999);
        check_name_key_value(names, 1, "99.txt", 99);

        // Check that the nodes on the third level has the expected limits
        // and names.
        let great_grand_kid4 = grand_kid2
            .get_array_for("Kids")
            .unwrap()
            .get_dict_at(0)
            .expect("great grand kid 4");
        check_limits_array(&great_grand_kid4, "0.txt", "2.txt");
        let names = great_grand_kid4.get_array_for("Names");
        check_name_key_value(names.clone(), 0, "0.txt", -5);
        check_name_key_value(names.clone(), 1, "1.txt", 111);
        check_name_key_value(names, 2, "2.txt", 222);

        let great_grand_kid5 = grand_kid2
            .get_array_for("Kids")
            .unwrap()
            .get_dict_at(1)
            .expect("great grand kid 5");
        check_limits_array(&great_grand_kid5, "3.txt", "6.txt");
        let names = great_grand_kid5.get_array_for("Names");
        check_name_key_value(names.clone(), 0, "3.txt", 333);
        check_name_key_value(names.clone(), 1, "4.txt", 444);
        check_name_key_value(names.clone(), 2, "5.txt", 555);
        check_name_key_value(names, 3, "6.txt", 666);
    }

    #[test]
    fn cpdf_name_tree_test_delete_from_kids() {
        let root_dict = Dictionary::new();
        fill_name_tree_dict(&root_dict);
        let name_tree = NameTree::create_for_testing(Rc::clone(&root_dict));

        // Retrieve the kid dictionaries.
        let kid1 = name_tree
            .get_root_for_testing()
            .get_array_for("Kids")
            .unwrap()
            .get_dict_at(0)
            .expect("kid1");
        let grand_kid2 = kid1
            .get_array_for("Kids")
            .unwrap()
            .get_dict_at(0)
            .expect("grand kid 2");
        let grand_kid3 = kid1
            .get_array_for("Kids")
            .unwrap()
            .get_dict_at(1)
            .expect("grand kid 3");
        let great_grand_kid4 = grand_kid2
            .get_array_for("Kids")
            .unwrap()
            .get_dict_at(0)
            .expect("great grand kid 4");
        let great_grand_kid5 = grand_kid2
            .get_array_for("Kids")
            .unwrap()
            .get_dict_at(1)
            .expect("great grand kid 5");
        let _ = grand_kid3;

        // Check that deleting an out-of-bound index would fail.
        assert!(!name_tree.delete_value_and_name(5));

        // Delete the name "9.txt", and check that its node gets deleted and
        // its parent node's limits get updated.
        assert_eq!(lookup_integer(&name_tree, "9.txt"), Some(999));
        let (_, name) = name_tree.lookup_value_and_name(4).unwrap();
        assert_eq!(name, "9.txt");
        assert_eq!(kid1.get_array_for("Kids").unwrap().size(), 2);
        assert!(name_tree.delete_value_and_name(4));
        assert_eq!(kid1.get_array_for("Kids").unwrap().size(), 1);
        check_limits_array(&kid1, "1.txt", "5.txt");

        // Delete the name "2.txt", and check that its node does not get
        // deleted, its node's limits get updated, and no other limits get
        // updated.
        assert_eq!(lookup_integer(&name_tree, "2.txt"), Some(222));
        let (_, name) = name_tree.lookup_value_and_name(1).unwrap();
        assert_eq!(name, "2.txt");
        assert_eq!(great_grand_kid4.get_array_for("Names").unwrap().size(), 4);
        assert!(name_tree.delete_value_and_name(1));
        assert_eq!(great_grand_kid4.get_array_for("Names").unwrap().size(), 2);
        check_limits_array(&great_grand_kid4, "1.txt", "1.txt");
        check_limits_array(&grand_kid2, "1.txt", "5.txt");
        check_limits_array(&kid1, "1.txt", "5.txt");

        // Delete the name "1.txt", and check that its node gets deleted, and
        // its parent's and gradparent's limits get updated.
        assert_eq!(lookup_integer(&name_tree, "1.txt"), Some(111));
        let (_, name) = name_tree.lookup_value_and_name(0).unwrap();
        assert_eq!(name, "1.txt");
        assert_eq!(grand_kid2.get_array_for("Kids").unwrap().size(), 2);
        assert!(name_tree.delete_value_and_name(0));
        assert_eq!(grand_kid2.get_array_for("Kids").unwrap().size(), 1);
        check_limits_array(&grand_kid2, "3.txt", "5.txt");
        check_limits_array(&kid1, "3.txt", "5.txt");

        // Delete the name "3.txt", and check that its node does not get
        // deleted, and its node's, its parent's, and its grandparent's
        // limits get updated.
        assert_eq!(lookup_integer(&name_tree, "3.txt"), Some(333));
        let (_, name) = name_tree.lookup_value_and_name(0).unwrap();
        assert_eq!(name, "3.txt");
        assert_eq!(great_grand_kid5.get_array_for("Names").unwrap().size(), 4);
        assert!(name_tree.delete_value_and_name(0));
        assert_eq!(great_grand_kid5.get_array_for("Names").unwrap().size(), 2);
        check_limits_array(&great_grand_kid5, "5.txt", "5.txt");
        check_limits_array(&grand_kid2, "5.txt", "5.txt");
        check_limits_array(&kid1, "5.txt", "5.txt");

        // Delete the name "5.txt", and check that all nodes in the tree get
        // deleted since they are now all empty.
        assert_eq!(lookup_integer(&name_tree, "5.txt"), Some(555));
        let (_, name) = name_tree.lookup_value_and_name(0).unwrap();
        assert_eq!(name, "5.txt");
        assert_eq!(
            name_tree
                .get_root_for_testing()
                .get_array_for("Kids")
                .unwrap()
                .size(),
            1
        );
        assert!(name_tree.delete_value_and_name(0));
        assert_eq!(
            name_tree
                .get_root_for_testing()
                .get_array_for("Kids")
                .unwrap()
                .size(),
            0
        );

        // Check that the tree is now empty.
        assert_eq!(name_tree.get_count(), 0);
        assert!(name_tree.lookup_value_and_name(0).is_none());
        assert!(!name_tree.delete_value_and_name(0));
    }

    #[test]
    fn lookup_named_dest_new_and_old_style() {
        let doc = Document::new(None, None);
        let root = Dictionary::new();
        doc.set_root_for_testing(Some(Rc::clone(&root)));
        assert!(NameTree::lookup_named_dest(&doc, &"a".into()).is_none());

        // The old style: a dictionary of names.
        let old = Dictionary::new();
        let old_dest = Array::new();
        old_dest.append(Number::new_int(1));
        old.set_for("a", &old_dest);
        let wrapped = Dictionary::new();
        let wrapped_dest = Array::new();
        wrapped_dest.append(Number::new_int(2));
        wrapped.set_for("D", &wrapped_dest);
        old.set_for("b", wrapped);
        root.set_for("Dests", old);
        let found = NameTree::lookup_named_dest(&doc, &"a".into()).unwrap();
        assert!(Rc::ptr_eq(&found, &old_dest));
        let found = NameTree::lookup_named_dest(&doc, &"b".into()).unwrap();
        assert!(Rc::ptr_eq(&found, &wrapped_dest));

        // The new style comes first.
        let names = Dictionary::new();
        let dests = Dictionary::new();
        let pairs = Array::new();
        let new_dest = Array::new();
        new_dest.append(Number::new_int(3));
        pairs.append(PdfString::new("a".into()));
        pairs.append(&new_dest);
        dests.set_for("Names", pairs);
        names.set_for("Dests", dests);
        root.set_for("Names", names);
        let found = NameTree::lookup_named_dest(&doc, &"a".into()).unwrap();
        assert!(Rc::ptr_eq(&found, &new_dest));
        let found = NameTree::lookup_named_dest(&doc, &"b".into()).unwrap();
        assert!(Rc::ptr_eq(&found, &wrapped_dest));
        assert!(NameTree::lookup_named_dest(&doc, &"c".into()).is_none());
    }

    #[test]
    fn tree_that_contains_itself() {
        let doc = Document::new(None, None);
        let root = Dictionary::new();
        let objnum = doc.add_indirect_object(&root);
        let kids = Array::new();
        kids.append(Reference::new(Some(doc.holder()), objnum));
        root.set_for("Kids", kids);
        let name_tree = NameTree::create_for_testing(root);
        assert!(name_tree.lookup_value("a").is_none());
        assert!(name_tree.lookup_value_and_name(0).is_none());
        assert_eq!(name_tree.get_count(), 0);
    }
}
