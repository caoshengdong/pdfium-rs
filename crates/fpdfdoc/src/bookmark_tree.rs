// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_bookmarktree.cpp, cpdf_bookmarktree.h

//! The outline of a document.

use std::rc::Rc;

use parser::Document;

use crate::bookmark::Bookmark;

/// `pdfium::catalog::kOutlines`
const CATALOG_OUTLINES: &str = "Outlines";

/// `CPDF_BookmarkTree`: the outline (the bookmarks) of a document.
///
/// The tree is read as the file has it, which may be damaged: an item whose
/// /Next is itself has no next sibling, but longer cycles, and items that
/// are their own descendants, are not noticed here. One who walks the tree
/// has to keep the items it has seen, or to stop at some count and depth, as
/// `FPDFBookmark_Find` does.
#[derive(Clone, Copy)]
pub struct BookmarkTree<'a> {
    document: &'a Document,
}

impl<'a> BookmarkTree<'a> {
    /// `CPDF_BookmarkTree(const CPDF_Document* doc)`
    pub fn new(document: &'a Document) -> Self {
        BookmarkTree { document }
    }

    /// `CPDF_BookmarkTree::GetFirstChild`: the first item below `parent`,
    /// or the first item of the outline for the bookmark without a
    /// dictionary. The result has no dictionary if there is none.
    pub fn get_first_child(&self, parent: &Bookmark) -> Bookmark {
        if let Some(parent_dict) = parent.get_dict() {
            return Bookmark::new(parent_dict.get_dict_for("First"));
        }

        let Some(root) = self.document.get_root() else {
            return Bookmark::new(None);
        };

        match root.get_dict_for(CATALOG_OUTLINES) {
            Some(outlines) => Bookmark::new(outlines.get_dict_for("First")),
            None => Bookmark::new(None),
        }
    }

    /// `CPDF_BookmarkTree::GetNextSibling`: the item after `bookmark`. The
    /// result has no dictionary if there is none.
    pub fn get_next_sibling(&self, bookmark: &Bookmark) -> Bookmark {
        let Some(dict) = bookmark.get_dict() else {
            return Bookmark::new(None);
        };

        let next = dict.get_dict_for("Next");
        match next {
            Some(next) if !Rc::ptr_eq(&next, dict) => Bookmark::new(Some(next)),
            _ => Bookmark::new(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parser::{Dictionary, PdfString, Reference};

    fn item(doc: &Document, title: &str) -> (Rc<Dictionary>, u32) {
        let dict = Dictionary::new();
        dict.set_for("Title", PdfString::new(title.into()));
        let objnum = doc.add_indirect_object(&dict);
        (dict, objnum)
    }

    fn reference(doc: &Document, objnum: u32) -> Rc<Reference> {
        Reference::new(Some(doc.holder()), objnum)
    }

    #[test]
    fn no_root_and_no_outline() {
        let doc = Document::new(None, None);
        let tree = BookmarkTree::new(&doc);
        assert!(
            tree.get_first_child(&Bookmark::new(None))
                .get_dict()
                .is_none()
        );
        assert!(
            tree.get_next_sibling(&Bookmark::new(None))
                .get_dict()
                .is_none()
        );

        doc.set_root_for_testing(Some(Dictionary::new()));
        assert!(
            tree.get_first_child(&Bookmark::new(None))
                .get_dict()
                .is_none()
        );
    }

    #[test]
    fn walk() {
        let doc = Document::new(None, None);
        let root = Dictionary::new();
        let outlines = Dictionary::new();
        let (a, a_num) = item(&doc, "a");
        let (b, b_num) = item(&doc, "b");
        let (a1, a1_num) = item(&doc, "a1");
        outlines.set_for("First", reference(&doc, a_num));
        a.set_for("Next", reference(&doc, b_num));
        a.set_for("First", reference(&doc, a1_num));
        // The last item points to itself.
        b.set_for("Next", reference(&doc, b_num));
        root.set_for("Outlines", outlines);
        doc.set_root_for_testing(Some(root));

        let tree = BookmarkTree::new(&doc);
        let first = tree.get_first_child(&Bookmark::new(None));
        assert_eq!(first.get_title(), "a");
        let child = tree.get_first_child(&first);
        assert!(Rc::ptr_eq(child.get_dict().unwrap(), &a1));
        assert!(tree.get_first_child(&child).get_dict().is_none());
        assert!(tree.get_next_sibling(&child).get_dict().is_none());
        let second = tree.get_next_sibling(&first);
        assert_eq!(second.get_title(), "b");
        assert!(tree.get_next_sibling(&second).get_dict().is_none());
    }
}
