// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_contentmarks.cpp, cpdf_contentmarks.h,
// cpdf_contentmarkitem.cpp, cpdf_contentmarkitem.h

//! The marked content that a page object is in: `CPDF_ContentMarks`, a list
//! of `CPDF_ContentMarkItem`s from the outermost to the innermost.
//!
//! PDFium keeps the items in a vector and copies the vector at each `BMC`
//! or `BDC`, which takes memory with the square of the depth. Here a list
//! is an item with the list around it, so that adding a mark shares all
//! that is there. Changing the marks of an object is editing and left out.

use std::rc::Rc;

use fxcrt::ByteString;
use parser::Dictionary;

/// `CPDF_ContentMarkItem::ParamType` with what goes with it.
#[derive(Debug, Clone)]
enum Param {
    /// `kNone`
    None,
    /// `kPropertiesDict`: the /Properties of the resources, and the name of
    /// the entry.
    PropertiesDict(Rc<Dictionary>, ByteString),
    /// `kDirectDict`
    DirectDict(Rc<Dictionary>),
}

/// `CPDF_ContentMarkItem`: a tag, and the property list of `BDC`.
#[derive(Debug, Clone)]
pub struct ContentMarkItem {
    mark_name: ByteString,
    param: Param,
}

/// `CPDF_ContentMarkItem::ParamType`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamType {
    /// `BMC`
    None,
    /// `BDC` with a name of the /Properties of the resources.
    PropertiesDict,
    /// `BDC` with a dictionary.
    DirectDict,
}

impl ContentMarkItem {
    /// `CPDF_ContentMarkItem::GetName`: the tag.
    pub fn get_name(&self) -> &ByteString {
        &self.mark_name
    }

    /// `CPDF_ContentMarkItem::GetParamType`
    pub fn get_param_type(&self) -> ParamType {
        match self.param {
            Param::None => ParamType::None,
            Param::PropertiesDict(..) => ParamType::PropertiesDict,
            Param::DirectDict(_) => ParamType::DirectDict,
        }
    }

    /// `CPDF_ContentMarkItem::GetParam`: the property list.
    pub fn get_param(&self) -> Option<Rc<Dictionary>> {
        match &self.param {
            Param::None => None,
            Param::PropertiesDict(holder, name) => holder.get_dict_for(name),
            Param::DirectDict(dict) => Some(Rc::clone(dict)),
        }
    }

    /// `CPDF_ContentMarkItem::GetPropertyName`: the name of the property
    /// list in the resources; empty if it is not from there.
    pub fn get_property_name(&self) -> &[u8] {
        match &self.param {
            Param::PropertiesDict(_, name) => name,
            _ => &[],
        }
    }
}

/// An item with the marks around it.
#[derive(Debug)]
struct Node {
    item: ContentMarkItem,
    outer: Option<Rc<Node>>,
    count: usize,
}

impl Drop for Node {
    /// Drops the marks around this one in a loop: they can be very many.
    fn drop(&mut self) {
        let mut outer = self.outer.take();
        while let Some(mut node) = outer.and_then(Rc::into_inner) {
            outer = node.outer.take();
        }
    }
}

/// `CPDF_ContentMarks`. Cloning it shares the items.
#[derive(Debug, Clone, Default)]
pub struct ContentMarks {
    innermost: Option<Rc<Node>>,
}

impl ContentMarks {
    /// `CPDF_ContentMarks()`
    pub fn new() -> Self {
        Self::default()
    }

    /// `CPDF_ContentMarks::CountItems`
    pub fn count_items(&self) -> usize {
        self.innermost.as_ref().map_or(0, |node| node.count)
    }

    /// The items from the innermost to the outermost.
    pub fn iter_from_innermost(&self) -> impl Iterator<Item = &ContentMarkItem> {
        std::iter::successors(self.innermost.as_deref(), |node| node.outer.as_deref())
            .map(|node| &node.item)
    }

    /// `CPDF_ContentMarks::GetItem`: the item at an index, 0 being the
    /// outermost.
    pub fn get_item(&self, index: usize) -> Option<&ContentMarkItem> {
        let from_innermost = self.count_items().checked_sub(index)?.checked_sub(1)?;
        self.iter_from_innermost().nth(from_innermost)
    }

    /// `CPDF_ContentMarks::GetMarkedContentID`: the /MCID of the outermost
    /// item that has one, or -1.
    pub fn get_marked_content_id(&self) -> i32 {
        self.iter_from_innermost()
            .filter_map(ContentMarkItem::get_param)
            .filter(|dict| dict.key_exist("MCID"))
            .last()
            .map_or(-1, |dict| dict.get_integer_for("MCID"))
    }

    fn push(&mut self, mark_name: ByteString, param: Param) {
        let outer = self.innermost.take();
        self.innermost = Some(Rc::new(Node {
            count: outer.as_ref().map_or(0, |node| node.count) + 1,
            item: ContentMarkItem { mark_name, param },
            outer,
        }));
    }

    /// `CPDF_ContentMarks::AddMark`
    pub fn add_mark(&mut self, name: ByteString) {
        self.push(name, Param::None);
    }

    /// `CPDF_ContentMarks::AddMarkWithDirectDict`: the item gets a copy of
    /// the dictionary.
    pub fn add_mark_with_direct_dict(&mut self, name: ByteString, dict: &Rc<Dictionary>) {
        let copy = parser::Object::from(dict).deep_clone();
        let param = match copy.as_dictionary() {
            Some(dict) => Param::DirectDict(Rc::clone(dict)),
            None => Param::None,
        };
        self.push(name, param);
    }

    /// `CPDF_ContentMarks::AddMarkWithPropertiesHolder`
    pub fn add_mark_with_properties_holder(
        &mut self,
        name: ByteString,
        holder: Rc<Dictionary>,
        property_name: ByteString,
    ) {
        self.push(name, Param::PropertiesDict(holder, property_name));
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file.
    use super::*;
    use crate::test_support::{dict, int};

    #[test]
    fn nested_marks() {
        let mut outer = ContentMarks::new();
        assert_eq!(outer.count_items(), 0);
        assert!(outer.get_item(0).is_none());
        assert_eq!(outer.get_marked_content_id(), -1);
        outer.add_mark("Artifact".into());

        let mut inner = outer.clone();
        let direct = dict(vec![("MCID", int(7))]);
        inner.add_mark_with_direct_dict("P".into(), &direct);
        // The item has a copy.
        direct.set_for("MCID", int(8));
        let holder = dict(vec![("MC0", dict(vec![("MCID", int(9))]).into())]);
        inner.add_mark_with_properties_holder("Span".into(), holder.clone(), "MC0".into());

        assert_eq!(outer.count_items(), 1);
        assert_eq!(inner.count_items(), 3);
        let names: Vec<_> = (0..3)
            .map(|i| inner.get_item(i).unwrap().get_name().clone())
            .collect();
        assert_eq!(names, ["Artifact", "P", "Span"]);
        assert!(inner.get_item(3).is_none());
        // The outermost /MCID.
        assert_eq!(inner.get_marked_content_id(), 7);
        assert_eq!(outer.get_marked_content_id(), -1);

        let item = inner.get_item(0).unwrap();
        assert_eq!(item.get_param_type(), ParamType::None);
        assert!(item.get_param().is_none());
        let item = inner.get_item(1).unwrap();
        assert_eq!(item.get_param_type(), ParamType::DirectDict);
        assert_eq!(item.get_property_name(), b"");
        let item = inner.get_item(2).unwrap();
        assert_eq!(item.get_param_type(), ParamType::PropertiesDict);
        assert_eq!(item.get_property_name(), b"MC0");
        assert_eq!(item.get_param().unwrap().get_integer_for("MCID"), 9);
        // The property list is looked up when it is asked for.
        holder.remove_for("MC0");
        assert!(item.get_param().is_none());
    }

    #[test]
    fn very_deep_marks() {
        let mut stack = vec![ContentMarks::new()];
        for _ in 0..200_000 {
            let mut marks = stack.last().unwrap().clone();
            marks.add_mark("P".into());
            stack.push(marks);
        }
        let last = stack.pop().unwrap();
        assert_eq!(last.count_items(), 200_000);
        drop(stack);
        drop(last);
    }
}
