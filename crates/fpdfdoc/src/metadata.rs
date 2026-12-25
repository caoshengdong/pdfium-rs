// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfdoc/cpdf_metadata.cpp, cpdf_metadata.h

//! The metadata stream of a document, as far as PDFium reads it: whether it
//! says that the document is a form shared through Acrobat's workflow.

use std::rc::Rc;

use fxcrt::stream::ReadOnlySpanStream;
use fxcrt::widestring;
use parser::{Stream, StreamAcc};

use crate::xml::{XmlElement, XmlParser};

/// `UnsupportedFeature`: what PDFium tells its embedder that it does not
/// support.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum UnsupportedFeature {
    DocumentXfaForm = 1,
    DocumentPortableCollection = 2,
    DocumentAttachment = 3,
    DocumentSecurity = 4,
    DocumentSharedReview = 5,
    DocumentSharedFormAcrobat = 6,
    DocumentSharedFormFilesystem = 7,
    DocumentSharedFormEmail = 8,

    Annotation3d = 11,
    AnnotationMovie = 12,
    AnnotationSound = 13,
    AnnotationScreenMedia = 14,
    AnnotationScreenRichMedia = 15,
    AnnotationAttachment = 16,
    AnnotationSignature = 17,
}

/// `kMaxMetaDataDepth`
const MAX_META_DATA_DEPTH: i32 = 128;

/// `CheckForSharedFormInternal`
fn check_for_shared_form_internal(
    depth: i32,
    element: XmlElement<'_>,
    unsupported: &mut Vec<UnsupportedFeature>,
) -> bool {
    if depth >= MAX_META_DATA_DEPTH {
        return false;
    }

    let attr = element.get_attribute("xmlns:adhocwf");
    if attr == "http://ns.adobe.com/AcrobatAdhocWorkflow/1.0/" {
        let mut child = element.node().get_first_child();
        while let Some(node) = child {
            child = node.get_next_sibling();
            let Some(child_elem) = node.as_element() else {
                continue;
            };

            if child_elem.get_name() != "adhocwf:workflowType" {
                continue;
            }

            match widestring::get_integer(&child_elem.get_text_data()) {
                0 => unsupported.push(UnsupportedFeature::DocumentSharedFormEmail),
                1 => unsupported.push(UnsupportedFeature::DocumentSharedFormAcrobat),
                2 => unsupported.push(UnsupportedFeature::DocumentSharedFormFilesystem),
                _ => {}
            }
            // We only care about the first one we find.
            break;
        }
    }

    let mut child = element.node().get_first_child();
    while let Some(node) = child {
        if let Some(xml_element) = node.as_element()
            && !check_for_shared_form_internal(depth + 1, xml_element, unsupported)
        {
            return false;
        }
        child = node.get_next_sibling();
    }
    true
}

/// `CPDF_Metadata`: the /Metadata stream of the catalog.
#[derive(Debug, Clone)]
pub struct Metadata {
    stream: Rc<Stream>,
}

impl Metadata {
    /// `CPDF_Metadata(RetainPtr<const CPDF_Stream> pStream)`
    pub fn new(stream: Rc<Stream>) -> Self {
        Metadata { stream }
    }

    /// `CPDF_Metadata::CheckForSharedForm`: the kinds of shared form that
    /// the metadata names, in the order of the text. Empty for metadata
    /// that is not XML as PDFium reads it.
    pub fn check_for_shared_form(&self) -> Vec<UnsupportedFeature> {
        let mut acc = StreamAcc::new(Rc::clone(&self.stream));
        acc.load_all_data_filtered();

        let stream = Rc::new(ReadOnlySpanStream::new(Vec::from(acc.get_span())));
        let mut parser = XmlParser::new(stream);
        let Some(doc) = parser.parse() else {
            return Vec::new();
        };

        let mut unsupported = Vec::new();
        check_for_shared_form_internal(0, doc.get_root(), &mut unsupported);
        unsupported
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfdoc/cpdf_metadata_unittest.cpp

    use super::*;

    fn check(data: &str) -> Vec<UnsupportedFeature> {
        let stream = Stream::from_span(data.as_bytes());
        let metadata = Metadata::new(stream);
        metadata.check_for_shared_form()
    }

    #[test]
    fn cpdf_metadata_test_check_shared_form_email_at_top_level() {
        let data = "<?xml charset=\"utf-8\"?>\n\
            <node xmlns:adhocwf=\"http://ns.adobe.com/AcrobatAdhocWorkflow/1.0/\">\n\
            <adhocwf:workflowType>0</adhocwf:workflowType>\n\
            <adhocwf:version>1.1</adhocwf:version>\n\
            </node>";

        let results = check(data);
        assert_eq!(results, [UnsupportedFeature::DocumentSharedFormEmail]);
    }

    #[test]
    fn cpdf_metadata_test_check_shared_form_acrobat_at_top_level() {
        let data = "<?xml charset=\"utf-8\"?>\n\
            <node xmlns:adhocwf=\"http://ns.adobe.com/AcrobatAdhocWorkflow/1.0/\">\n\
            <adhocwf:workflowType>1</adhocwf:workflowType>\n\
            <adhocwf:version>1.1</adhocwf:version>\n\
            </node>";

        let results = check(data);
        assert_eq!(results, [UnsupportedFeature::DocumentSharedFormAcrobat]);
    }

    #[test]
    fn cpdf_metadata_test_check_shared_form_filesystem_at_top_level() {
        let data = "<?xml charset=\"utf-8\"?>\n\
            <node xmlns:adhocwf=\"http://ns.adobe.com/AcrobatAdhocWorkflow/1.0/\">\n\
            <adhocwf:workflowType>2</adhocwf:workflowType>\n\
            <adhocwf:version>1.1</adhocwf:version>\n\
            </node>";

        let results = check(data);
        assert_eq!(results, [UnsupportedFeature::DocumentSharedFormFilesystem]);
    }

    #[test]
    fn cpdf_metadata_test_check_shared_form_without_workflow() {
        let data = "<?xml charset=\"utf-8\"?>\n\
            <node xmlns:adhocwf=\"http://ns.adobe.com/AcrobatAdhocWorkflow/1.0/\">\n\
            <adhocwf:state>2</adhocwf:state>\n\
            <adhocwf:version>1.1</adhocwf:version>\n\
            </node>";

        let results = check(data);
        assert_eq!(results.len(), 0);
    }

    #[test]
    fn cpdf_metadata_test_check_shared_form_as_child() {
        let data = "<?xml charset=\"utf-8\"?>\n\
            <grandparent><parent>\n\
            <node xmlns:adhocwf=\"http://ns.adobe.com/AcrobatAdhocWorkflow/1.0/\">\n\
            <adhocwf:workflowType>0</adhocwf:workflowType>\n\
            <adhocwf:version>1.1</adhocwf:version>\n\
            </node>\
            </parent></grandparent>";

        let results = check(data);
        assert_eq!(results, [UnsupportedFeature::DocumentSharedFormEmail]);
    }

    #[test]
    fn cpdf_metadata_test_check_shared_form_as_no_adhoc() {
        let data = "<?xml charset=\"utf-8\"?>\n\
            <node></node>";

        let results = check(data);
        assert_eq!(results.len(), 0);
    }

    #[test]
    fn cpdf_metadata_test_check_shared_form_exceed_max_depth() {
        // Node <parent> has the depth of 130, which exceeds the maximum node
        // depth of `kMaxMetaDataDepth`.
        let mut data = String::from("<?xml charset=\"utf-8\"?>\n");
        for _ in 0..13 {
            data += &"<node>".repeat(10);
            data += "\n";
        }
        data += "<parent>\n\
            <node xmlns:adhocwf=\"http://ns.adobe.com/AcrobatAdhocWorkflow/1.0/\">\n\
            <adhocwf:workflowType>0</adhocwf:workflowType>\n\
            <adhocwf:version>1.1</adhocwf:version>\n\
            </node>\
            </parent>";

        let results = check(&data);
        assert_eq!(results.len(), 0);

        // With four levels less the node of the workflow is at depth 128,
        // the first that is not looked at; with five less it is found.
        let results = check(&data.replacen(&"<node>".repeat(4), "", 1));
        assert_eq!(results.len(), 0);
        let results = check(&data.replacen(&"<node>".repeat(5), "", 1));
        assert_eq!(results, [UnsupportedFeature::DocumentSharedFormEmail]);
    }

    #[test]
    fn cpdf_metadata_test_check_shared_form_wrong_namespace() {
        let data = "<?xml charset=\"utf-8\"?>\n\
            <node xmlns:adhocwf=\"http://ns.adobe.com/AcrobatAdhocWorkflow/2.0/\">\n\
            <adhocwf:workflowType>1</adhocwf:workflowType>\n\
            <adhocwf:version>1.1</adhocwf:version>\n\
            </node>";

        let results = check(data);
        assert_eq!(results.len(), 0);
    }

    #[test]
    fn cpdf_metadata_test_check_shared_form_multiple_errors() {
        let data = "<?xml charset=\"utf-8\"?>\n\
            <grandparent>\
            <parent>\n\
            <node xmlns:adhocwf=\"http://ns.adobe.com/AcrobatAdhocWorkflow/1.0/\">\n\
            <adhocwf:workflowType>0</adhocwf:workflowType>\n\
            <adhocwf:version>1.1</adhocwf:version>\n\
            </node>\
            </parent>\
            <node2 \
            xmlns:adhocwf=\"http://ns.adobe.com/AcrobatAdhocWorkflow/1.0/\">\n\
            <adhocwf:workflowType>2</adhocwf:workflowType>\n\
            <adhocwf:version>1.1</adhocwf:version>\n\
            </node2>\
            <node3 \
            xmlns:adhocwf=\"http://ns.adobe.com/AcrobatAdhocWorkflow/1.0/\">\n\
            <adhocwf:workflowType>1</adhocwf:workflowType>\n\
            <adhocwf:version>1.1</adhocwf:version>\n\
            </node3>\
            </grandparent>";

        let results = check(data);
        assert_eq!(
            results,
            [
                UnsupportedFeature::DocumentSharedFormEmail,
                UnsupportedFeature::DocumentSharedFormFilesystem,
                UnsupportedFeature::DocumentSharedFormAcrobat,
            ]
        );
    }

    #[test]
    fn not_xml_and_empty() {
        assert!(check("").is_empty());
        assert!(check("this is not XML").is_empty());
        assert!(check("<a></b>").is_empty());
    }
}
