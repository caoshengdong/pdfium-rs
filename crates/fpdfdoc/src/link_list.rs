// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_linklist.cpp, cpdf_linklist.h

//! The link annotations of the pages of a document.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use fxcrt::PointF;
use parser::{Dictionary, Document, LinkListIface};

use crate::link::Link;

/// The annotations of a page in the order of its /Annots, with `None` for
/// those that are not links.
type PageLinks = Rc<Vec<Option<Rc<Dictionary>>>>;

/// `CPDF_LinkList`: the link annotations of the pages that were asked for,
/// kept by the object number of the page.
///
/// PDFium takes a `CPDF_Page`, of which it uses the dictionary; here the
/// dictionary of the page is given.
#[derive(Default)]
pub struct LinkList {
    page_map: RefCell<BTreeMap<u32, PageLinks>>,
}

impl LinkListIface for LinkList {}

impl LinkList {
    /// `CPDF_LinkList()`
    pub fn new() -> Self {
        LinkList::default()
    }

    /// `GetLinkList` of fpdfsdk/fpdf_doc.cpp: the link list that a document
    /// keeps (`CPDF_Document::GetLinksContext`), made the first time.
    pub fn for_document(doc: &Document) -> Rc<LinkList> {
        if let Some(context) = doc.get_links_context() {
            let context: Rc<dyn std::any::Any> = context;
            if let Ok(list) = context.downcast::<LinkList>() {
                return list;
            }
        }
        let list = Rc::new(LinkList::new());
        doc.set_links_context(Some(Rc::clone(&list) as Rc<dyn LinkListIface>));
        list
    }

    /// `CPDF_LinkList::GetLinkAtPoint`: the link of the page at a point
    /// given in page coordinates, and its z-order, which is its index in
    /// the /Annots of the page. Of several links at the point, it is the
    /// last one, which is on top. The edges of a rectangle belong to it.
    pub fn get_link_at_point(&self, page_dict: &Dictionary, point: PointF) -> Option<(Link, i32)> {
        let page_link_list = self.get_page_links(page_dict)?;

        for (annot_index, annot) in page_link_list.iter().enumerate().rev() {
            let Some(annot) = annot else {
                continue;
            };

            let link = Link::new(Rc::clone(annot));
            if !link.get_rect().contains_point(point) {
                continue;
            }

            // `pdfium::checked_cast<int32_t>(annot_index)`
            let z_order = i32::try_from(annot_index).unwrap_or(i32::MAX);
            return Some((link, z_order));
        }
        None
    }

    /// `CPDF_LinkList::GetPageLinks`: the annotations of a page in the
    /// order of its /Annots, with `None` for those that are not links, to
    /// preserve z-order. `None` for a page whose dictionary is not an
    /// indirect object.
    pub fn get_page_links(&self, page_dict: &Dictionary) -> Option<PageLinks> {
        let objnum = page_dict.get_obj_num();
        if objnum == 0 {
            return None;
        }

        if let Some(links) = self.page_map.borrow().get(&objnum) {
            return Some(Rc::clone(links));
        }

        let mut page_link_list = Vec::new();
        if let Some(annot_list) = page_dict.get_array_for("Annots") {
            for i in 0..annot_list.size() {
                let annot = annot_list.get_dict_at(i);
                let add_link = annot
                    .as_ref()
                    .is_some_and(|annot| annot.get_byte_string_for("Subtype") == "Link");
                // Add non-links as `None` to preserve z-order.
                page_link_list.push(if add_link { annot } else { None });
            }
        }
        let page_link_list = Rc::new(page_link_list);
        self.page_map
            .borrow_mut()
            .insert(objnum, Rc::clone(&page_link_list));
        Some(page_link_list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fxcrt::FloatRect;
    use parser::{Array, Name};

    fn annot(subtype: &str, rect: FloatRect) -> Rc<Dictionary> {
        let dict = Dictionary::new();
        dict.set_for("Subtype", Name::new(subtype));
        dict.set_rect_for("Rect", &rect);
        dict
    }

    #[test]
    fn link_at_point() {
        let doc = Document::new(None, None);
        let page = Dictionary::new();
        let list = LinkList::new();

        // A page that is not an indirect object has no links.
        assert!(
            list.get_link_at_point(&page, PointF::new(1.0, 1.0))
                .is_none()
        );

        doc.add_indirect_object(&page);
        let annots = Array::new();
        let lower = annot("Link", FloatRect::new(0.0, 0.0, 100.0, 100.0));
        let note = annot("Text", FloatRect::new(0.0, 0.0, 300.0, 300.0));
        // Not normalized: right to left, top to bottom.
        let upper = annot("Link", FloatRect::new(150.0, 150.0, 50.0, 50.0));
        annots.append(&lower);
        annots.append(&note);
        annots.append(&upper);
        page.set_for("Annots", annots);

        // Only the lower link.
        let (link, z_order) = list
            .get_link_at_point(&page, PointF::new(10.0, 10.0))
            .unwrap();
        assert!(Rc::ptr_eq(link.get_dict(), &lower));
        assert_eq!(z_order, 0);

        // Both: the one that comes later is on top.
        let (link, z_order) = list
            .get_link_at_point(&page, PointF::new(75.0, 75.0))
            .unwrap();
        assert!(Rc::ptr_eq(link.get_dict(), &upper));
        assert_eq!(z_order, 2);

        // An edge belongs to the rectangle.
        let (link, _) = list
            .get_link_at_point(&page, PointF::new(150.0, 50.0))
            .unwrap();
        assert!(Rc::ptr_eq(link.get_dict(), &upper));

        // Only the annotation that is no link.
        assert!(
            list.get_link_at_point(&page, PointF::new(200.0, 200.0))
                .is_none()
        );
        assert!(
            list.get_link_at_point(&page, PointF::new(150.5, 50.0))
                .is_none()
        );

        // The links of a page are kept.
        let links = list.get_page_links(&page).unwrap();
        assert_eq!(links.len(), 3);
        assert!(links[1].is_none());
        page.remove_for("Annots");
        assert!(
            list.get_link_at_point(&page, PointF::new(10.0, 10.0))
                .is_some()
        );
        assert!(
            LinkList::new()
                .get_link_at_point(&page, PointF::new(10.0, 10.0))
                .is_none()
        );
    }

    #[test]
    fn list_of_a_document() {
        let doc = Document::new(None, None);
        let first = LinkList::for_document(&doc);
        let second = LinkList::for_document(&doc);
        assert!(Rc::ptr_eq(&first, &second));
    }
}
