// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/page/cpdf_occontext.cpp

//! The part of `CPDF_OCContext` that needs page objects. The rest is
//! [`fpdfdoc::oc_context`].

use fpdfdoc::oc_context::OcContext;
use page::contentmarks::ParamType;
use page::pageobject::PageObjectBase;

/// `CPDF_OCContext::CheckPageObjectVisible`: whether none of the content
/// marks of the object belongs to optional content that is hidden.
pub fn check_page_object_visible(context: &OcContext, object: &PageObjectBase) -> bool {
    let marks = object.get_content_marks();
    for i in 0..marks.count_items() {
        if let Some(item) = marks.get_item(i)
            && *item.get_name() == "OC"
            && item.get_param_type() == ParamType::PropertiesDict
            && !context.check_ocg_dict_visible(item.get_param().as_ref())
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use fpdfdoc::oc_context::UsageType;
    use page::contentmarks::ContentMarks;
    use page::pathobject::PathObject;
    use parser::{Array, Dictionary, Document, Name, Reference};

    use super::*;

    #[test]
    fn hidden_by_a_mark() {
        let doc = Document::new(None, None);
        let ocg = Dictionary::new();
        ocg.set_for("Type", Name::new("OCG"));
        let objnum = doc.add_indirect_object(Rc::clone(&ocg));
        let reference = || Reference::new(Some(doc.holder()), objnum);
        let ocgs = Array::new();
        ocgs.append(reference());
        let off = Array::new();
        off.append(reference());
        let config = Dictionary::new();
        config.set_for("OFF", &off);
        let properties = Dictionary::new();
        properties.set_for("OCGs", &ocgs);
        properties.set_for("D", &config);
        let root = Dictionary::new();
        root.set_for("OCProperties", &properties);
        doc.set_root_for_testing(Some(root));

        let resources = Dictionary::new();
        resources.set_for("MC0", reference());

        let visible = |tag: &str, direct: bool| {
            let context = OcContext::new(&doc, UsageType::View);
            let mut marks = ContentMarks::new();
            if direct {
                marks.add_mark_with_direct_dict(tag.into(), &ocg);
            } else {
                marks.add_mark_with_properties_holder(
                    tag.into(),
                    Rc::clone(&resources),
                    "MC0".into(),
                );
            }
            // An innermost mark that says nothing.
            marks.add_mark("Artifact".into());
            let mut object = PathObject::new(0);
            object.set_content_marks(&marks);
            check_page_object_visible(&context, &object)
        };
        assert!(!visible("OC", false));
        assert!(visible("Span", false));
        assert!(visible("OC", true));
    }
}
