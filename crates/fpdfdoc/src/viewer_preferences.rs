// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_viewerpreferences.cpp,
// cpdf_viewerpreferences.h

//! Viewer preferences.

use std::rc::Rc;

use fxcrt::ByteString;
use fxcrt::bytestring::AsByteStringView;
use parser::{Array, Dictionary, Document, to_name};

/// `pdfium::catalog::kViewerPreferences`
const CATALOG_VIEWER_PREFERENCES: &str = "ViewerPreferences";

/// `CPDF_ViewerPreferences`: what a document asks of the program that shows
/// or prints it (/ViewerPreferences).
#[derive(Clone, Copy)]
pub struct ViewerPreferences<'a> {
    doc: &'a Document,
}

impl<'a> ViewerPreferences<'a> {
    /// `CPDF_ViewerPreferences(const CPDF_Document* doc)`
    pub fn new(doc: &'a Document) -> Self {
        ViewerPreferences { doc }
    }

    /// `CPDF_ViewerPreferences::IsDirectionR2L`: whether the document is
    /// read from right to left.
    pub fn is_direction_r2l(&self) -> bool {
        self.get_viewer_preferences()
            .is_some_and(|dict| dict.get_byte_string_for("Direction") == "R2L")
    }

    /// `CPDF_ViewerPreferences::PrintScaling`: whether the print dialog is
    /// to offer scaling.
    pub fn print_scaling(&self) -> bool {
        self.get_viewer_preferences()
            .is_none_or(|dict| dict.get_byte_string_for("PrintScaling") != "None")
    }

    /// `CPDF_ViewerPreferences::NumCopies`: the number of copies to print:
    /// 1 without viewer preferences, 0 if they do not say.
    pub fn num_copies(&self) -> i32 {
        self.get_viewer_preferences()
            .map_or(1, |dict| dict.get_integer_for("NumCopies"))
    }

    /// `CPDF_ViewerPreferences::PrintPageRange`
    pub fn print_page_range(&self) -> Option<Rc<Array>> {
        self.get_viewer_preferences()?
            .get_array_for("PrintPageRange")
    }

    /// `CPDF_ViewerPreferences::Duplex`: the paper handling to print with:
    /// "None" without viewer preferences, empty if they do not say.
    pub fn duplex(&self) -> ByteString {
        match self.get_viewer_preferences() {
            Some(dict) => dict.get_byte_string_for("Duplex"),
            None => ByteString::from("None"),
        }
    }

    /// `CPDF_ViewerPreferences::GenericName`: gets the entry for `key`, if
    /// it is a name.
    pub fn generic_name(&self, key: impl AsByteStringView) -> Option<ByteString> {
        let dict = self.get_viewer_preferences()?;
        let name = to_name(dict.get_object_for(key))?;
        Some(name.get_string())
    }

    /// `CPDF_ViewerPreferences::GetViewerPreferences`
    fn get_viewer_preferences(&self) -> Option<Rc<Dictionary>> {
        self.doc
            .get_root()?
            .get_dict_for(CATALOG_VIEWER_PREFERENCES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parser::{Name, Number, PdfString};

    #[test]
    fn without_preferences() {
        let doc = Document::new(None, None);
        let preferences = ViewerPreferences::new(&doc);
        assert!(!preferences.is_direction_r2l());
        assert!(preferences.print_scaling());
        assert_eq!(preferences.num_copies(), 1);
        assert!(preferences.print_page_range().is_none());
        assert_eq!(preferences.duplex(), "None");
        assert!(preferences.generic_name("Duplex").is_none());

        doc.set_root_for_testing(Some(Dictionary::new()));
        assert_eq!(preferences.num_copies(), 1);
        assert_eq!(preferences.duplex(), "None");
    }

    #[test]
    fn with_preferences() {
        let doc = Document::new(None, None);
        let root = Dictionary::new();
        let dict = Dictionary::new();
        root.set_for("ViewerPreferences", &dict);
        doc.set_root_for_testing(Some(root));
        let preferences = ViewerPreferences::new(&doc);

        // What an empty dictionary gives is not what none gives.
        assert!(!preferences.is_direction_r2l());
        assert!(preferences.print_scaling());
        assert_eq!(preferences.num_copies(), 0);
        assert!(preferences.duplex().is_empty());

        dict.set_for("Direction", Name::new("R2L"));
        dict.set_for("PrintScaling", Name::new("None"));
        dict.set_for("NumCopies", Number::new_int(3));
        dict.set_for("Duplex", Name::new("DuplexFlipLongEdge"));
        dict.set_for(
            "NonFullScreenPageMode",
            PdfString::new("UseOutlines".into()),
        );
        let range = Array::new();
        range.append(Number::new_int(1));
        range.append(Number::new_int(4));
        dict.set_for("PrintPageRange", &range);

        assert!(preferences.is_direction_r2l());
        assert!(!preferences.print_scaling());
        assert_eq!(preferences.num_copies(), 3);
        assert_eq!(preferences.duplex(), "DuplexFlipLongEdge");
        assert!(Rc::ptr_eq(&preferences.print_page_range().unwrap(), &range));
        assert_eq!(
            preferences.generic_name("Duplex"),
            Some(ByteString::from("DuplexFlipLongEdge"))
        );
        // Only a name counts.
        assert!(preferences.generic_name("NonFullScreenPageMode").is_none());
        assert!(preferences.generic_name("Missing").is_none());
    }
}
