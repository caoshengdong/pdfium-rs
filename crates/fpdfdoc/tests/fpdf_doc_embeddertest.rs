// Copyright 2015 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: fpdfsdk/fpdf_doc_embeddertest.cpp, and of
// fpdfsdk/fpdf_view_embeddertest.cpp the tests of named destinations and of
// viewer preferences

//! PDFium's embedder tests of the document level, with its test files.
//!
//! The tests are written against the public API of PDFium (fpdfsdk), which
//! is not part of this crate. What a function of that API does on top of
//! core/fpdfdoc is done here by a function of the same name, taken from
//! fpdfsdk/fpdf_doc.cpp and fpdfsdk/fpdf_view.cpp, so that a test goes
//! through the same steps.
//!
//! Not ported: the tests of what this crate does not have (deleting pages
//! and saving, the file identifier, the metadata text of the information
//! dictionary, XFA), the null arguments of the C API, and the buffer
//! handling of the C API, of which only the text is compared.

use std::collections::HashSet;
use std::rc::Rc;

use fpdfdoc::dest::{PDFDEST_VIEW_FIT, PDFDEST_VIEW_UNKNOWN_MODE, PDFDEST_VIEW_XYZ};
use fpdfdoc::{
    AAction, AActionType, Action, ActionType, Bookmark, BookmarkTree, Dest, Link, LinkList,
    NameTree, PageLabel, RgbColor, ViewerPreferences,
};
use fxcrt::stream::FileAccessStream;
use fxcrt::{ByteString, PointF, widestring};
use parser::decode::pdf_decode_text;
use parser::{Array, Dictionary, Document, Name, Object, to_name};

const PDFACTION_UNSUPPORTED: u32 = 0;
const PDFACTION_GOTO: u32 = 1;
const PDFACTION_REMOTEGOTO: u32 = 2;
const PDFACTION_URI: u32 = 3;
const PDFACTION_LAUNCH: u32 = 4;
const PDFACTION_EMBEDDEDGOTO: u32 = 5;

const FPDFPAGE_AACTION_OPEN: i32 = 0;
const FPDFPAGE_AACTION_CLOSE: i32 = 1;

const FIRST_ALTERNATE: &str = "FirstAlternate";
const LAST_ALTERNATE: &str = "LastAlternate";

/// `EmbedderTest::OpenDocument`
fn open_document(name: &str) -> Rc<Document> {
    let path = format!("{}/tests/resources/{name}", env!("CARGO_MANIFEST_DIR"));
    let file = FileAccessStream::create_from_filename(path).expect("the test file");
    let doc = Document::new(None, None);
    doc.load_doc(Rc::new(file), &"".into())
        .expect("the document opens");
    doc
}

/// `FPDF_LoadPage`, as far as it goes without a page: the dictionary of
/// the page, which is given a /Type if it has none (`CPDF_Page()`).
fn load_page(doc: &Document, page_index: i32) -> Option<Rc<Dictionary>> {
    let dict = doc.get_page_dictionary(page_index)?;
    // `CPDF_Page::IsValidPageDictLoose`
    match dict.get_object_for("Type") {
        None => dict.set_for("Type", Name::new("Page")),
        Some(page_type) => {
            if !to_name(page_type.get_direct()).is_some_and(|name| name.get_string() == "Page") {
                return None;
            }
        }
    }
    Some(dict)
}

/// `FPDF_GetNamedDestByName`
fn fpdf_get_named_dest_by_name(doc: &Document, name: &str) -> Option<Rc<Array>> {
    if name.is_empty() {
        return None;
    }
    NameTree::lookup_named_dest(doc, &ByteString::from(name))
}

/// `FPDF_CountNamedDests`
fn fpdf_count_named_dests(doc: &Document) -> u32 {
    let Some(root) = doc.get_root() else {
        return 0;
    };

    let name_tree = NameTree::create(doc, b"Dests");
    let count = name_tree.map_or(0, |name_tree| name_tree.get_count());
    let old_style = root
        .get_dict_for("Dests")
        .map_or(0, |old_style_dests| old_style_dests.size());
    count
        .checked_add(old_style)
        .and_then(|count| u32::try_from(count).ok())
        .unwrap_or(0)
}

/// `FPDF_GetNamedDest`: the destination with this index and its name.
fn fpdf_get_named_dest(doc: &Document, index: i32) -> Option<(Rc<Array>, String)> {
    if index < 0 {
        return None;
    }

    let root = doc.get_root()?;

    let name_tree = NameTree::create(doc, b"Dests");
    let name_tree_count = name_tree
        .as_ref()
        .map_or(0, |name_tree| name_tree.get_count());
    let (dest_obj, name) = if index as usize >= name_tree_count {
        // If |index| is out of bounds, then try to retrieve the Nth old style
        // named destination. Where N is 0-indexed, with N = index -
        // name_tree_count.
        let dest = root.get_dict_for("Dests")?;

        let checked_count = i32::try_from(name_tree_count)
            .ok()?
            .checked_add(i32::try_from(dest.size()).ok()?)?;
        if index >= checked_count {
            return None;
        }

        let index = index as usize - name_tree_count;
        let (key, value) = dest.entries().into_iter().nth(index)?;
        (value.get_direct(), pdf_decode_text(key.as_bytes()))
    } else {
        let (value, name) = name_tree?.lookup_value_and_name(index as usize)?;
        (Some(value), name)
    };
    let mut dest_obj = dest_obj?;
    if let Some(dict) = dest_obj.as_dictionary() {
        dest_obj = Object::Array(dict.get_array_for("D")?);
    }
    let array = dest_obj.as_array()?;
    Some((Rc::clone(array), name))
}

/// `FPDFDest_GetView`: the zoom mode and its parameters.
fn fpdf_dest_get_view(dest: Option<&Rc<Array>>) -> (i32, Vec<f32>) {
    let Some(dest) = dest else {
        return (0, Vec::new());
    };
    let destination = Dest::new(Some(Rc::clone(dest)));
    let params = (0..destination.get_num_params())
        .map(|i| destination.get_param(i))
        .collect();
    (destination.get_zoom_mode(), params)
}

/// `FPDFAction_GetType`
fn fpdf_action_get_type(action: &Action) -> u32 {
    if !action.has_dict() {
        return PDFACTION_UNSUPPORTED;
    }
    match action.get_type() {
        ActionType::GoTo => PDFACTION_GOTO,
        ActionType::GoToR => PDFACTION_REMOTEGOTO,
        ActionType::GoToE => PDFACTION_EMBEDDEDGOTO,
        ActionType::Uri => PDFACTION_URI,
        ActionType::Launch => PDFACTION_LAUNCH,
        _ => PDFACTION_UNSUPPORTED,
    }
}

/// `FPDFAction_GetDest`
fn fpdf_action_get_dest(doc: &Document, action: &Action) -> Option<Rc<Array>> {
    let action_type = fpdf_action_get_type(action);
    if action_type != PDFACTION_GOTO
        && action_type != PDFACTION_REMOTEGOTO
        && action_type != PDFACTION_EMBEDDEDGOTO
    {
        return None;
    }
    action.get_dest(doc).get_array().cloned()
}

/// `FPDFAction_GetFilePath`: the path in UTF-8; `None` where the function
/// returns 0.
fn fpdf_action_get_file_path(action: &Action) -> Option<ByteString> {
    let action_type = fpdf_action_get_type(action);
    if action_type != PDFACTION_REMOTEGOTO
        && action_type != PDFACTION_EMBEDDEDGOTO
        && action_type != PDFACTION_LAUNCH
    {
        return None;
    }
    Some(widestring::to_utf8(&action.get_file_path()))
}

/// `FPDFAction_GetURIPath`: `None` where the function returns 0.
fn fpdf_action_get_uri_path(doc: &Document, action: &Action) -> Option<ByteString> {
    if fpdf_action_get_type(action) != PDFACTION_URI {
        return None;
    }
    Some(action.get_uri(doc))
}

/// `FPDFLink_GetLinkAtPoint`
fn fpdf_link_get_link_at_point(doc: &Document, page: &Dictionary, x: f64, y: f64) -> Option<Link> {
    let link_list = LinkList::for_document(doc);
    link_list
        .get_link_at_point(page, PointF::new(x as f32, y as f32))
        .map(|(link, _)| link)
}

/// `FPDFLink_GetLinkZOrderAtPoint`
fn fpdf_link_get_link_z_order_at_point(doc: &Document, page: &Dictionary, x: f64, y: f64) -> i32 {
    let link_list = LinkList::for_document(doc);
    link_list
        .get_link_at_point(page, PointF::new(x as f32, y as f32))
        .map_or(-1, |(_, z_order)| z_order)
}

/// `FPDFLink_GetDest`
fn fpdf_link_get_dest(doc: &Document, link: &Link) -> Option<Rc<Array>> {
    let dest = link.get_dest(doc);
    if let Some(array) = dest.get_array() {
        return Some(Rc::clone(array));
    }
    // If this link is not directly associated with a dest, we try to get
    // action
    let action = link.get_action();
    if !action.has_dict() {
        return None;
    }
    action.get_dest(doc).get_array().cloned()
}

/// `FPDFBookmark_GetDest`
fn fpdf_bookmark_get_dest(doc: &Document, bookmark: &Bookmark) -> Option<Rc<Array>> {
    bookmark.get_dict()?;
    let dest = bookmark.get_dest(doc);
    if let Some(array) = dest.get_array() {
        return Some(Rc::clone(array));
    }
    // If this bookmark is not directly associated with a dest, we try to get
    // action
    let action = bookmark.get_action();
    if !action.has_dict() {
        return None;
    }
    action.get_dest(doc).get_array().cloned()
}

/// `FPDFBookmark_GetColor`
fn fpdf_bookmark_get_color(bookmark: &Bookmark) -> Option<RgbColor> {
    let color = bookmark.get_color()?;
    if color.red > 1.0 || color.green > 1.0 || color.blue > 1.0 {
        return None;
    }
    if color.red < 0.0 || color.green < 0.0 || color.blue < 0.0 {
        return None;
    }
    Some(color)
}

fn dict_ptr(bookmark: &Bookmark) -> *const Dictionary {
    bookmark.get_dict().map_or(std::ptr::null(), Rc::as_ptr)
}

/// `FindBookmark` of fpdf_doc.cpp
fn find_bookmark(
    tree: &BookmarkTree<'_>,
    bookmark: Bookmark,
    title: &str,
    visited: &mut HashSet<*const Dictionary>,
) -> Bookmark {
    // Return if already checked to avoid circular calling.
    if visited.contains(&dict_ptr(&bookmark)) {
        return Bookmark::new(None);
    }
    visited.insert(dict_ptr(&bookmark));

    if bookmark.get_dict().is_some()
        && widestring::compare_no_case(&bookmark.get_title(), title) == 0
    {
        // First check this item.
        return bookmark;
    }

    // Go into children items.
    let mut child = tree.get_first_child(&bookmark);
    while child.get_dict().is_some() && !visited.contains(&dict_ptr(&child)) {
        // Check this item and its children.
        let found = find_bookmark(tree, child.clone(), title, visited);
        if found.get_dict().is_some() {
            return found;
        }
        child = tree.get_next_sibling(&child);
    }
    Bookmark::new(None)
}

/// `FPDFBookmark_Find`
fn fpdf_bookmark_find(doc: &Document, title: &str) -> Option<Bookmark> {
    if title.is_empty() {
        return None;
    }

    let tree = BookmarkTree::new(doc);
    let mut visited = HashSet::new();
    let found = find_bookmark(&tree, Bookmark::new(None), title, &mut visited);
    found.get_dict().is_some().then_some(found)
}

/// `FPDFBookmark_GetFirstChild`
fn fpdf_bookmark_get_first_child(doc: &Document, bookmark: Option<&Bookmark>) -> Option<Bookmark> {
    let tree = BookmarkTree::new(doc);
    let parent = bookmark.cloned().unwrap_or_else(|| Bookmark::new(None));
    let child = tree.get_first_child(&parent);
    child.get_dict().is_some().then_some(child)
}

/// `FPDFBookmark_GetNextSibling`
fn fpdf_bookmark_get_next_sibling(doc: &Document, bookmark: &Bookmark) -> Option<Bookmark> {
    let tree = BookmarkTree::new(doc);
    let sibling = tree.get_next_sibling(bookmark);
    sibling.get_dict().is_some().then_some(sibling)
}

/// `FPDF_GetPageAAction`
fn fpdf_get_page_aaction(page: &Dictionary, aa_type: i32) -> Option<Action> {
    let aa = AAction::new(page.get_dict_for("AA"));
    let action_type = if aa_type == FPDFPAGE_AACTION_OPEN {
        AActionType::OpenPage
    } else if aa_type == FPDFPAGE_AACTION_CLOSE {
        AActionType::ClosePage
    } else {
        return None;
    };
    if !aa.action_exist(action_type) {
        return None;
    }
    let action = aa.get_action(action_type);
    action.has_dict().then_some(action)
}

const DUPLEX_UNDEFINED: i32 = 0;
const SIMPLEX: i32 = 1;
const DUPLEX_FLIP_SHORT_EDGE: i32 = 2;
const DUPLEX_FLIP_LONG_EDGE: i32 = 3;

/// `FPDF_VIEWERREF_GetDuplex`
fn fpdf_viewerref_get_duplex(doc: &Document) -> i32 {
    let view_ref = ViewerPreferences::new(doc);
    let duplex = view_ref.duplex();
    if duplex == "Simplex" {
        return SIMPLEX;
    }
    if duplex == "DuplexFlipShortEdge" {
        return DUPLEX_FLIP_SHORT_EDGE;
    }
    if duplex == "DuplexFlipLongEdge" {
        return DUPLEX_FLIP_LONG_EDGE;
    }
    DUPLEX_UNDEFINED
}

/// `FPDF_GetPageLabel`
fn fpdf_get_page_label(doc: &Document, page_index: i32) -> Option<String> {
    if page_index < 0 {
        return None;
    }
    PageLabel::new(doc).get_label(page_index)
}

#[test]
fn fpdf_doc_embedder_test_dest_get_page_index() {
    let doc = open_document("named_dests.pdf");

    // Page number directly in item from Dests NameTree.
    let dest = fpdf_get_named_dest_by_name(&doc, "First");
    assert!(dest.is_some());
    assert_eq!(Dest::new(dest).get_dest_page_index(&doc), 1);

    // Page number via object reference in item from Dests NameTree.
    let dest = fpdf_get_named_dest_by_name(&doc, "Next");
    assert!(dest.is_some());
    assert_eq!(Dest::new(dest).get_dest_page_index(&doc), 1);

    // Page number directly in item from Dests dictionary.
    let dest = fpdf_get_named_dest_by_name(&doc, FIRST_ALTERNATE);
    assert!(dest.is_some());
    assert_eq!(Dest::new(dest).get_dest_page_index(&doc), 11);

    // Invalid object reference in item from Dests NameTree.
    let dest = fpdf_get_named_dest_by_name(&doc, LAST_ALTERNATE);
    assert!(dest.is_some());
    assert_eq!(Dest::new(dest).get_dest_page_index(&doc), -1);
}

#[test]
fn fpdf_doc_embedder_test_dest_get_view() {
    let doc = open_document("named_dests.pdf");

    let (mode, params) = fpdf_dest_get_view(None);
    assert_eq!(mode, PDFDEST_VIEW_UNKNOWN_MODE);
    assert!(params.is_empty());

    let dest = fpdf_get_named_dest_by_name(&doc, "First");
    assert!(dest.is_some());
    let (mode, params) = fpdf_dest_get_view(dest.as_ref());
    assert_eq!(mode, PDFDEST_VIEW_XYZ);
    assert_eq!(params, [0.0, 0.0, 1.0]);

    let dest = fpdf_get_named_dest_by_name(&doc, "Next");
    assert!(dest.is_some());
    let (mode, params) = fpdf_dest_get_view(dest.as_ref());
    assert_eq!(mode, PDFDEST_VIEW_FIT);
    assert!(params.is_empty());

    let dest = fpdf_get_named_dest_by_name(&doc, FIRST_ALTERNATE);
    assert!(dest.is_some());
    let (mode, params) = fpdf_dest_get_view(dest.as_ref());
    assert_eq!(mode, PDFDEST_VIEW_XYZ);
    assert_eq!(params, [200.0, 400.0, 800.0]);

    let dest = fpdf_get_named_dest_by_name(&doc, LAST_ALTERNATE);
    assert!(dest.is_some());
    let (mode, params) = fpdf_dest_get_view(dest.as_ref());
    assert_eq!(mode, PDFDEST_VIEW_XYZ);
    assert_eq!(params, [0.0, 0.0, -200.0]);
}

#[test]
fn fpdf_doc_embedder_test_dest_get_location_in_page() {
    let doc = open_document("named_dests.pdf");

    let dest = fpdf_get_named_dest_by_name(&doc, "First");
    assert!(dest.is_some());

    // NULL argument case
    assert!(Dest::new(None).get_xyz().is_none());

    // Actual argument case.
    let xyz = Dest::new(dest).get_xyz().unwrap();
    assert_eq!(xyz.x, Some(0.0));
    assert_eq!(xyz.y, Some(0.0));
    assert_eq!(xyz.zoom, Some(1.0));
}

#[test]
fn fpdf_doc_embedder_test_bug_1506_first() {
    let doc = open_document("bug_1506.pdf");

    let dest = fpdf_get_named_dest_by_name(&doc, "First");
    assert!(dest.is_some());
    assert_eq!(Dest::new(dest).get_dest_page_index(&doc), 3);
}

#[test]
fn fpdf_doc_embedder_test_bug_1506_second() {
    let doc = open_document("bug_1506.pdf");

    for i in [0, 2] {
        assert!(load_page(&doc, i).is_some());
    }

    let dest = fpdf_get_named_dest_by_name(&doc, "First");
    assert!(dest.is_some());
    assert_eq!(Dest::new(dest).get_dest_page_index(&doc), 3);
}

#[test]
fn fpdf_doc_embedder_test_bug_1506_third() {
    let doc = open_document("bug_1506.pdf");

    for i in [0, 1, 3] {
        assert!(load_page(&doc, i).is_some());
    }

    let dest = fpdf_get_named_dest_by_name(&doc, "First");
    assert!(dest.is_some());
    assert_eq!(Dest::new(dest).get_dest_page_index(&doc), 3);
}

#[test]
fn fpdf_doc_embedder_test_bug_680376() {
    let doc = open_document("bug_680376.pdf");

    // Page number directly in item from Dests NameTree.
    let dest = fpdf_get_named_dest_by_name(&doc, "First");
    assert!(dest.is_some());
    assert_eq!(Dest::new(dest).get_dest_page_index(&doc), -1);
}

#[test]
fn fpdf_doc_embedder_test_bug_821454() {
    let doc = open_document("bug_821454.pdf");

    let page = load_page(&doc, 0).unwrap();

    let link1 = fpdf_link_get_link_at_point(&doc, &page, 150.0, 360.0).unwrap();
    let link2 = fpdf_link_get_link_at_point(&doc, &page, 150.0, 420.0).unwrap();

    assert_eq!(
        fpdf_link_get_link_z_order_at_point(&doc, &page, 150.0, 360.0),
        0
    );
    assert_eq!(
        fpdf_link_get_link_z_order_at_point(&doc, &page, 150.0, 420.0),
        1
    );
    // Where there is no link.
    assert!(fpdf_link_get_link_at_point(&doc, &page, 150.0, 390.0).is_none());
    assert_eq!(
        fpdf_link_get_link_z_order_at_point(&doc, &page, 150.0, 390.0),
        -1
    );

    let dest1 = fpdf_link_get_dest(&doc, &link1);
    assert!(dest1.is_some());
    let dest2 = fpdf_link_get_dest(&doc, &link2);
    assert!(dest2.is_some());

    let dest1 = Dest::new(dest1);
    let dest2 = Dest::new(dest2);
    assert_eq!(dest1.get_dest_page_index(&doc), 0);
    assert_eq!(dest2.get_dest_page_index(&doc), 0);

    {
        let xyz = dest1.get_xyz().unwrap();
        assert_eq!(xyz.x, Some(100.0));
        assert_eq!(xyz.y, Some(200.0));
        assert_eq!(xyz.zoom, None);
    }
    {
        let xyz = dest2.get_xyz().unwrap();
        assert_eq!(xyz.x, Some(150.0));
        assert_eq!(xyz.y, Some(250.0));
        assert_eq!(xyz.zoom, None);
    }
}

/// The action of the link that is nearly the size of the whole page.
fn action_of_the_link(doc: &Document) -> Action {
    let page = load_page(doc, 0).unwrap();
    let link = fpdf_link_get_link_at_point(doc, &page, 100.0, 100.0).unwrap();
    let action = link.get_action();
    assert!(action.has_dict());
    action
}

#[test]
fn fpdf_doc_embedder_test_action_bad_arguments() {
    let doc = open_document("launch_action.pdf");
    let action = Action::new(None);
    assert_eq!(fpdf_action_get_type(&action), PDFACTION_UNSUPPORTED);

    assert!(fpdf_action_get_dest(&doc, &action).is_none());
    assert!(fpdf_action_get_file_path(&action).is_none());
    assert!(fpdf_action_get_uri_path(&doc, &action).is_none());
}

#[test]
fn fpdf_doc_embedder_test_action_launch() {
    let doc = open_document("launch_action.pdf");

    let action = action_of_the_link(&doc);
    assert_eq!(fpdf_action_get_type(&action), PDFACTION_LAUNCH);

    assert_eq!(fpdf_action_get_file_path(&action).unwrap(), "test.pdf");

    // Other public methods are not appropriate for launch actions.
    assert!(fpdf_action_get_dest(&doc, &action).is_none());
    assert!(fpdf_action_get_uri_path(&doc, &action).is_none());
}

#[test]
fn fpdf_doc_embedder_test_action_uri() {
    let doc = open_document("uri_action.pdf");

    let action = action_of_the_link(&doc);
    assert_eq!(fpdf_action_get_type(&action), PDFACTION_URI);

    assert_eq!(
        fpdf_action_get_uri_path(&doc, &action).unwrap(),
        "https://example.com/page.html"
    );

    // Other public methods are not appropriate for URI actions
    assert!(fpdf_action_get_dest(&doc, &action).is_none());
    assert!(fpdf_action_get_file_path(&action).is_none());
}

#[test]
fn fpdf_doc_embedder_test_action_uri_non_ascii() {
    let doc = open_document("uri_action_nonascii.pdf");

    let action = action_of_the_link(&doc);
    assert_eq!(fpdf_action_get_type(&action), PDFACTION_URI);

    // FPDFAction_GetURIPath() may return data in any encoding, or even with
    // bad encoding.
    assert_eq!(
        fpdf_action_get_uri_path(&doc, &action).unwrap().as_bytes(),
        b"https://example.com/\xA5octal\xC7chars"
    );
}

#[test]
fn fpdf_doc_embedder_test_action_goto() {
    let doc = open_document("goto_action.pdf");

    let action = action_of_the_link(&doc);
    assert_eq!(fpdf_action_get_type(&action), PDFACTION_GOTO);

    assert!(fpdf_action_get_dest(&doc, &action).is_some());

    // Other public methods are not appropriate for GoTo actions.
    assert!(fpdf_action_get_file_path(&action).is_none());
    assert!(fpdf_action_get_uri_path(&doc, &action).is_none());
}

#[test]
fn fpdf_doc_embedder_test_action_embedded_goto() {
    let doc = open_document("gotoe_action.pdf");

    let action = action_of_the_link(&doc);
    assert_eq!(fpdf_action_get_type(&action), PDFACTION_EMBEDDEDGOTO);

    let dest = fpdf_action_get_dest(&doc, &action);
    assert!(dest.is_some());

    let (mode, params) = fpdf_dest_get_view(dest.as_ref());
    assert_eq!(mode, PDFDEST_VIEW_FIT);
    assert!(params.is_empty());

    assert_eq!(
        fpdf_action_get_file_path(&action).unwrap(),
        "ExampleFile.pdf"
    );
}

#[test]
fn fpdf_doc_embedder_test_action_nonesuch() {
    let doc = open_document("nonesuch_action.pdf");

    let action = action_of_the_link(&doc);
    assert_eq!(fpdf_action_get_type(&action), PDFACTION_UNSUPPORTED);

    // No public methods are appropriate for unsupported actions.
    assert!(fpdf_action_get_dest(&doc, &action).is_none());
    assert!(fpdf_action_get_file_path(&action).is_none());
    assert!(fpdf_action_get_uri_path(&doc, &action).is_none());
}

#[test]
fn fpdf_doc_embedder_test_no_bookmarks() {
    // Open a file with no bookmarks.
    let doc = open_document("named_dests.pdf");

    assert!(fpdf_bookmark_get_first_child(&doc, None).is_none());
    assert!(fpdf_bookmark_find(&doc, "").is_none());
    assert!(fpdf_bookmark_find(&doc, "anything").is_none());
    let none = Bookmark::new(None);
    assert_eq!(none.get_title(), "");
    assert!(fpdf_bookmark_get_next_sibling(&doc, &none).is_none());
    assert!(fpdf_bookmark_get_dest(&doc, &none).is_none());
    assert!(!none.get_action().has_dict());
}

#[test]
fn fpdf_doc_embedder_test_bookmarks() {
    // Open a file with many bookmarks.
    let doc = open_document("bookmarks.pdf");

    let child = fpdf_bookmark_get_first_child(&doc, None).unwrap();
    assert_eq!(child.get_title(), "A Good Beginning");
    assert_eq!(child.get_count(), 0);
    assert_eq!(Bookmark::new(None).get_count(), 0);

    assert!(fpdf_bookmark_get_dest(&doc, &child).is_none());
    assert!(!child.get_action().has_dict());

    let grand_child = fpdf_bookmark_get_first_child(&doc, Some(&child));
    assert!(grand_child.is_none());

    let sibling = fpdf_bookmark_get_next_sibling(&doc, &child).unwrap();
    assert_eq!(sibling.get_title(), "Open Middle");
    assert!(sibling.get_action().has_dict());
    assert_eq!(sibling.get_count(), 1);

    let sibling2 = fpdf_bookmark_get_next_sibling(&doc, &sibling).unwrap();
    assert_eq!(sibling2.get_title(), "A Good Closed Ending");
    assert_eq!(sibling2.get_count(), -2);

    assert!(fpdf_bookmark_get_next_sibling(&doc, &sibling2).is_none());

    let grand_child = fpdf_bookmark_get_first_child(&doc, Some(&sibling)).unwrap();
    assert_eq!(grand_child.get_title(), "Open Middle Descendant");
    assert_eq!(grand_child.get_count(), 0);
    assert!(fpdf_bookmark_get_dest(&doc, &grand_child).is_some());

    assert!(fpdf_bookmark_get_next_sibling(&doc, &grand_child).is_none());
}

#[test]
fn fpdf_doc_embedder_test_find_bookmarks() {
    // Open a file with many bookmarks.
    let doc = open_document("bookmarks.pdf");

    // Find the first one, based on its known title.
    let child = fpdf_bookmark_find(&doc, "A Good Beginning").unwrap();

    // Check that the string matches.
    assert_eq!(child.get_title(), "A Good Beginning");

    // Check that it is them same as the one returned by GetFirstChild.
    let first = fpdf_bookmark_get_first_child(&doc, None).unwrap();
    assert!(Rc::ptr_eq(
        child.get_dict().unwrap(),
        first.get_dict().unwrap()
    ));

    // Try to find one using a non-existent title.
    assert!(fpdf_bookmark_find(&doc, "A BAD Beginning").is_none());
}

#[test]
fn fpdf_doc_embedder_test_find_bookmarks_with_color() {
    let doc = open_document("bookmarks_color.pdf");

    for title in [
        "No Color Array",
        "Color Is Not An Array",
        "Color Array Has The Wrong Number Of Elements",
        "Color Array Has Entries Greater Than 1",
        "Color Array Has Entries Less Than 0",
    ] {
        let bookmark = fpdf_bookmark_find(&doc, title).unwrap();
        assert!(fpdf_bookmark_get_color(&bookmark).is_none(), "{title}");
    }

    let bookmark = fpdf_bookmark_find(&doc, "Valid Color Array").unwrap();
    let color = fpdf_bookmark_get_color(&bookmark).unwrap();
    assert_eq!(color.red, 0.1);
    assert_eq!(color.green, 0.2);
    assert_eq!(color.blue, 0.3);
}

#[test]
fn fpdf_doc_embedder_test_bookmark_style() {
    let doc = open_document("bookmarks_style.pdf");

    let bookmark = fpdf_bookmark_find(&doc, "No Style").unwrap();
    assert_eq!(bookmark.get_style(), 0);

    let bookmark = fpdf_bookmark_find(&doc, "Style Is Not An Int").unwrap();
    assert_eq!(bookmark.get_style(), 0);

    let bookmark = fpdf_bookmark_find(&doc, "Style Is 15").unwrap();
    // Value is passed on to the caller as is.
    assert_eq!(bookmark.get_style(), 15);

    let bookmark = fpdf_bookmark_find(&doc, "Style is Normal").unwrap();
    // 0 = 00 in binary, no styling.
    assert_eq!(bookmark.get_style(), 0);

    let bookmark = fpdf_bookmark_find(&doc, "Style is Bold and Italic").unwrap();
    // 3 = 11 in binary, bold and italic.
    assert_eq!(bookmark.get_style(), 3);
}

// Check circular bookmarks will not cause infinite loop.
#[test]
fn fpdf_doc_embedder_test_find_bookmarks_bug_420() {
    // Open a file with circular bookmarks.
    let doc = open_document("bookmarks_circular.pdf");

    // Try to find a title.
    assert!(fpdf_bookmark_find(&doc, "anything").is_none());
}

#[test]
fn fpdf_doc_embedder_test_get_page_aaction() {
    let doc = open_document("get_page_aaction.pdf");
    let page = load_page(&doc, 0).unwrap();

    assert!(fpdf_get_page_aaction(&page, FPDFPAGE_AACTION_CLOSE).is_none());
    assert!(fpdf_get_page_aaction(&page, -1).is_none());
    assert!(fpdf_get_page_aaction(&page, 999).is_none());

    let action = fpdf_get_page_aaction(&page, FPDFPAGE_AACTION_OPEN).unwrap();
    assert_eq!(fpdf_action_get_type(&action), PDFACTION_EMBEDDEDGOTO);

    assert_eq!(
        fpdf_action_get_file_path(&action).unwrap(),
        "\\\\127.0.0.1\\c$\\Program Files\\test.exe"
    );

    let page1 = load_page(&doc, 1).unwrap();
    assert!(fpdf_get_page_aaction(&page1, -1).is_none());
    // The second page has both.
    let action = fpdf_get_page_aaction(&page1, FPDFPAGE_AACTION_CLOSE).unwrap();
    assert_eq!(
        fpdf_action_get_file_path(&action).unwrap(),
        "\\\\127.0.0.1\\c$\\Program Files\\test_page_two_close.exe"
    );
}

#[test]
fn fpdf_doc_embedder_test_no_page_labels() {
    let doc = open_document("about_blank.pdf");
    assert_eq!(doc.get_page_count(), 1);

    assert!(fpdf_get_page_label(&doc, 0).is_none());
}

#[test]
fn fpdf_doc_embedder_test_get_page_labels() {
    let doc = open_document("page_labels.pdf");
    assert_eq!(doc.get_page_count(), 7);

    assert!(fpdf_get_page_label(&doc, -2).is_none());
    assert!(fpdf_get_page_label(&doc, -1).is_none());

    assert_eq!(fpdf_get_page_label(&doc, 0).unwrap(), "i");
    assert_eq!(fpdf_get_page_label(&doc, 1).unwrap(), "ii");
    assert_eq!(fpdf_get_page_label(&doc, 2).unwrap(), "1");
    assert_eq!(fpdf_get_page_label(&doc, 3).unwrap(), "2");
    assert_eq!(fpdf_get_page_label(&doc, 4).unwrap(), "zzA");
    assert_eq!(fpdf_get_page_label(&doc, 5).unwrap(), "zzB");
    assert_eq!(fpdf_get_page_label(&doc, 6).unwrap(), "");

    assert!(fpdf_get_page_label(&doc, 7).is_none());
    assert!(fpdf_get_page_label(&doc, 8).is_none());
}

#[test]
fn fpdf_view_embedder_test_named_dests() {
    let doc = open_document("named_dests.pdf");
    assert_eq!(fpdf_count_named_dests(&doc), 6);

    // Item is taken from Dests NameTree in named_dests.pdf.
    let (_, name) = fpdf_get_named_dest(&doc, 0).unwrap();
    assert_eq!(name, "First");

    // Item is taken from Dests NameTree but has a sub-dictionary in
    // named_dests.pdf.
    let (_, name) = fpdf_get_named_dest(&doc, 1).unwrap();
    assert_eq!(name, "Next");

    // Item is taken from Dests NameTree but has a bad sub-dictionary in
    // named_dests.pdf.
    assert!(fpdf_get_named_dest(&doc, 2).is_none());

    // Item is taken from Dests NameTree but has a vale of the wrong type in
    // named_dests.pdf.
    assert!(fpdf_get_named_dest(&doc, 3).is_none());

    // Item taken from the old-style Dests dictionary object in
    // named_dests.pdf.
    let (_, name) = fpdf_get_named_dest(&doc, 4).unwrap();
    assert_eq!(name, FIRST_ALTERNATE);

    // Item istaken from the old-style Dests dictionary object but has a
    // sub-dictionary in named_dests.pdf.
    let (_, name) = fpdf_get_named_dest(&doc, 5).unwrap();
    assert_eq!(name, LAST_ALTERNATE);

    // Try to retrieve non-existent item.
    assert!(fpdf_get_named_dest(&doc, 6).is_none());

    // Try to underflow/overflow the integer index.
    assert!(fpdf_get_named_dest(&doc, i32::MAX).is_none());
    assert!(fpdf_get_named_dest(&doc, i32::MIN).is_none());
    assert!(fpdf_get_named_dest(&doc, -1).is_none());
}

#[test]
fn fpdf_view_embedder_test_named_dests_by_name() {
    let doc = open_document("named_dests.pdf");

    // Empty string returns nullptr.
    assert!(fpdf_get_named_dest_by_name(&doc, "").is_none());

    // Item from Dests NameTree.
    let dest = fpdf_get_named_dest_by_name(&doc, "First").unwrap();

    let (dest_by_index, _) = fpdf_get_named_dest(&doc, 0).unwrap();
    assert!(Rc::ptr_eq(&dest_by_index, &dest));

    // Item from Dests dictionary.
    let dest = fpdf_get_named_dest_by_name(&doc, FIRST_ALTERNATE).unwrap();

    let (dest_by_index, _) = fpdf_get_named_dest(&doc, 4).unwrap();
    assert!(Rc::ptr_eq(&dest_by_index, &dest));

    // Bad value type for item from Dests NameTree array.
    assert!(fpdf_get_named_dest_by_name(&doc, "WrongType").is_none());

    // No such destination in either Dest NameTree or dictionary.
    assert!(fpdf_get_named_dest_by_name(&doc, "Bogus").is_none());
}

#[test]
fn fpdf_view_embedder_test_named_dests_old_style() {
    let doc = open_document("named_dests_old_style.pdf");

    assert_eq!(fpdf_count_named_dests(&doc), 2);

    // Test bad parameters.
    assert!(fpdf_get_named_dest_by_name(&doc, "").is_none());
    assert!(fpdf_get_named_dest_by_name(&doc, "NoSuchName").is_none());

    // These should return a valid destination.
    assert!(fpdf_get_named_dest_by_name(&doc, FIRST_ALTERNATE).is_some());
    assert!(fpdf_get_named_dest_by_name(&doc, LAST_ALTERNATE).is_some());

    // Test bad indices.
    assert!(fpdf_get_named_dest(&doc, -1).is_none());
    assert!(fpdf_get_named_dest(&doc, 2).is_none());

    // These should return a valid destination.
    let (_, name) = fpdf_get_named_dest(&doc, 0).unwrap();
    assert_eq!(name, FIRST_ALTERNATE);
    let (_, name) = fpdf_get_named_dest(&doc, 1).unwrap();
    assert_eq!(name, LAST_ALTERNATE);
}

#[test]
fn fpdf_view_embedder_test_named_dests_old_style_indirect() {
    let doc = open_document("named_dests_old_style_indirect.pdf");

    assert_eq!(fpdf_count_named_dests(&doc), 3);

    // The first entry is an indirect destination array for the second page.
    // Looking it up by index must give the same destination as by name.
    let dest = fpdf_get_named_dest_by_name(&doc, "IndirectArray").unwrap();
    assert_eq!(
        Dest::new(Some(Rc::clone(&dest))).get_dest_page_index(&doc),
        1
    );
    let (dest_by_index, name) = fpdf_get_named_dest(&doc, 0).unwrap();
    assert!(Rc::ptr_eq(&dest_by_index, &dest));
    assert_eq!(name, "IndirectArray");

    // The second entry is a dangling reference, so neither lookup finds a
    // destination, and FPDF_GetNamedDest() does not report the name.
    assert!(fpdf_get_named_dest_by_name(&doc, "IndirectDangling").is_none());
    assert!(fpdf_get_named_dest(&doc, 1).is_none());

    // The third entry is an indirect destination dictionary, whose /D array
    // is for the third page.
    let dest = fpdf_get_named_dest_by_name(&doc, "IndirectDict").unwrap();
    assert_eq!(
        Dest::new(Some(Rc::clone(&dest))).get_dest_page_index(&doc),
        2
    );
    let (dest_by_index, name) = fpdf_get_named_dest(&doc, 2).unwrap();
    assert!(Rc::ptr_eq(&dest_by_index, &dest));
    assert_eq!(name, "IndirectDict");
}

#[test]
fn fpdf_view_embedder_test_viewer_ref_dummy() {
    let doc = open_document("about_blank.pdf");
    let view_ref = ViewerPreferences::new(&doc);
    assert!(view_ref.print_scaling());
    assert_eq!(view_ref.num_copies(), 1);
    assert_eq!(fpdf_viewerref_get_duplex(&doc), DUPLEX_UNDEFINED);

    assert!(view_ref.generic_name("foo").is_none());

    assert!(view_ref.print_page_range().is_none());
    assert_eq!(fpdf_count_named_dests(&doc), 0);
}

#[test]
fn fpdf_view_embedder_test_viewer_ref() {
    let doc = open_document("viewer_ref.pdf");
    let view_ref = ViewerPreferences::new(&doc);
    assert!(view_ref.print_scaling());
    assert_eq!(view_ref.num_copies(), 5);
    assert_eq!(fpdf_viewerref_get_duplex(&doc), DUPLEX_UNDEFINED);

    // Test some corner cases.
    assert!(view_ref.generic_name("").is_none());
    assert!(view_ref.generic_name("foo").is_none());

    // Note "Foo" is a different key from "foo".
    assert_eq!(view_ref.generic_name("Foo").unwrap(), "foo");

    // Try to retrieve a boolean and an integer.
    assert!(view_ref.generic_name("HideToolbar").is_none());
    assert!(view_ref.generic_name("NumCopies").is_none());

    // Try more valid cases.
    assert_eq!(view_ref.generic_name("Direction").unwrap(), "R2L");
    assert!(view_ref.is_direction_r2l());
    assert_eq!(view_ref.generic_name("ViewArea").unwrap(), "CropBox");

    let page_range = view_ref.print_page_range().unwrap();
    assert_eq!(page_range.size(), 4);
    assert_eq!(page_range.get_integer_at(0), 0);
    assert_eq!(page_range.get_integer_at(1), 2);
    assert_eq!(page_range.get_integer_at(2), 4);
    assert_eq!(page_range.get_integer_at(3), 4);
}
