// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_document.cpp, cpdf_document.h

//! A document: its objects, its catalog, its pages.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::{Rc, Weak};

use fxcrt::ByteString;
use fxcrt::bytestring::AsByteStringView;
use fxcrt::stream::SeekableReadStream;

use crate::array::Array;
use crate::dictionary::Dictionary;
use crate::indirect_object_holder::IndirectObjectHolder;
use crate::object::{Name, Number, Object, to_dictionary, to_reference};
use crate::parser::{ParseError, ParsedObjectsHolder, Parser};
use crate::read_validator::ReadValidator;
use crate::reference::Reference;
use crate::stream::Stream;
use crate::stream_acc::StreamAcc;
use crate::utility::validate_dict_type;

/// `kMaxPageLevel`
const MAX_PAGE_LEVEL: usize = 1024;

/// `pdfium::catalog::kPages`
const CATALOG_PAGES: &str = "Pages";

/// `pdfium::page_object::kParent`
const PAGE_OBJECT_PARENT: &str = "Parent";

/// `CPDF_Document::Extension`: type from which the XFA extension can
/// subclass itself.
pub trait Extension: Any {
    /// `GetPageCount`
    fn get_page_count(&self) -> i32;
    /// `DeletePage`
    fn delete_page(&self, page_index: i32) -> u32;
    /// `ContainsExtensionForm`
    fn contains_extension_form(&self) -> bool;
    /// `ContainsExtensionFullForm`
    fn contains_extension_full_form(&self) -> bool;
    /// `ContainsExtensionForegroundForm`
    fn contains_extension_foreground_form(&self) -> bool;
    /// `PagesInserted`
    fn pages_inserted(&self, page_index: i32, num_pages: usize);
}

/// `CPDF_Document::LinkListIface`: the document merely helps manage the
/// lifetime. The layer that sets it gets its own type back by converting
/// the `Rc<dyn LinkListIface>` to `Rc<dyn Any>` and downcasting.
pub trait LinkListIface: Any {}

/// `CPDF_Document::PageDataIface`: the data that the page layer keeps for a
/// document (fonts, images, colour spaces, ...). The page layer gets its
/// own type back by converting the `Rc<dyn PageDataIface>` to `Rc<dyn Any>`
/// and downcasting.
pub trait PageDataIface: Any {
    /// `ClearStockFont`: called when the document is destroyed.
    fn clear_stock_font(&self);
    /// `GetFontFileStreamAcc`
    fn get_font_file_stream_acc(&self, font_stream: Rc<Stream>) -> Option<Rc<StreamAcc>>;
    /// `MaybePurgeFontFileStreamAcc`
    fn maybe_purge_font_file_stream_acc(&self, stream_acc: Rc<StreamAcc>);
    /// `MaybePurgeImage`
    fn maybe_purge_image(&self, objnum: u32);
    /// `SetDocument`: called once, when the document is made.
    fn set_document(&self, doc: Weak<Document>);
}

/// `CPDF_Document::RenderDataIface`: the data that the render layer keeps
/// for a document. See [`PageDataIface`] for how to get the type back.
pub trait RenderDataIface: Any {
    /// `SetDocument`: called once, when the document is made.
    fn set_document(&self, doc: Weak<Document>);
}

/// `NodeType`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NodeType {
    /// /Type /Pages, AKA page tree node.
    Branch,
    /// /Type /Page, AKA page object.
    Leaf,
}

/// `GetNodeType`. Note that this function may modify `kid_dict` to correct
/// PDF spec violations. Same reasoning as `count_pages` below.
fn get_node_type(kid_dict: &Dictionary) -> NodeType {
    let kid_type_value = kid_dict.get_name_for("Type");
    if kid_type_value == "Pages" {
        return NodeType::Branch;
    }
    if kid_type_value == "Page" {
        return NodeType::Leaf;
    }

    // Even though /Type is required for page tree nodes and page objects, PDFs
    // may not have them or have the wrong type. Tolerate these errors and guess
    // the type. Then fix the in-memory representation.
    let has_kids = kid_dict.key_exist("Kids");
    kid_dict.set_for("Type", Name::new(if has_kids { "Pages" } else { "Page" }));
    if has_kids {
        NodeType::Branch
    } else {
        NodeType::Leaf
    }
}

/// The address of a dictionary, which is what a
/// `std::set<RetainPtr<CPDF_Dictionary>>` orders and compares by.
fn dict_addr(dict: &Rc<Dictionary>) -> usize {
    Rc::as_ptr(dict) as usize
}

/// `CountPages`: returns a value in the range [0, `Document::PAGE_MAX_NUM`),
/// or `None` on error. Note that this function may modify `pages_dict` to
/// correct PDF spec violations. By normalizing the in-memory
/// representation, other code that reads the object do not have to deal
/// with the same spec violations again.
///
/// PDFium's function calls itself for each page tree node below
/// `pages_dict`, without a limit on the depth. Here the same walk is done
/// with a stack on the heap, so that a hostile file with a very deep tree
/// cannot exhaust the thread's stack.
fn count_pages(pages_dict: Rc<Dictionary>, visited_pages: &mut BTreeSet<usize>) -> Option<i32> {
    struct Frame {
        pages_dict: Rc<Dictionary>,
        kids_array: Rc<Array>,
        index: usize,
        count: i32,
    }

    /// The start of `CountPages` for one node: either its result at once, or
    /// the state to go through its kids.
    fn enter(pages_dict: Rc<Dictionary>) -> Result<i32, Frame> {
        // Required. See ISO 32000-1:2008 spec, table 29, but tolerate page tree nodes
        // that violate the spec.
        let count_from_dict = pages_dict.get_integer_for("Count");
        if count_from_dict > 0 && count_from_dict < Document::PAGE_MAX_NUM {
            return Ok(count_from_dict);
        }

        let Some(kids_array) = pages_dict.get_array_for("Kids") else {
            return Ok(0);
        };
        Err(Frame {
            pages_dict,
            kids_array,
            index: 0,
            count: 0,
        })
    }

    let mut stack: Vec<Frame> = Vec::new();
    // The result of the node that was just finished, for its parent.
    let mut returned: Option<i32> = match enter(pages_dict) {
        Ok(count) => return Some(count),
        Err(frame) => {
            stack.push(frame);
            None
        }
    };

    loop {
        let frame = stack.last_mut()?;
        if let Some(local_count) = returned.take() {
            // Back from a kid that is a branch.
            frame.count += local_count;
            if frame.count >= Document::PAGE_MAX_NUM {
                return None; // Error: too many pages.
            }
            frame.index += 1;
        }

        let mut descend: Option<Rc<Dictionary>> = None;
        while frame.index < frame.kids_array.size() {
            let kid_dict = frame.kids_array.get_dict_at(frame.index);
            let Some(kid_dict) = kid_dict else {
                frame.index += 1;
                continue;
            };
            if visited_pages.contains(&dict_addr(&kid_dict)) {
                frame.index += 1;
                continue;
            }

            let kid_type = get_node_type(&kid_dict);
            if kid_type == NodeType::Branch {
                descend = Some(kid_dict);
                break;
            }
            frame.count += 1;
            if frame.count >= Document::PAGE_MAX_NUM {
                return None; // Error: too many pages.
            }
            frame.index += 1;
        }

        match descend {
            Some(kid_dict) => {
                // Use |visited_pages| to help detect circular references of pages.
                visited_pages.insert(dict_addr(&kid_dict));
                match enter(Rc::clone(&kid_dict)) {
                    Ok(local_count) => {
                        visited_pages.remove(&dict_addr(&kid_dict));
                        returned = Some(local_count);
                    }
                    Err(frame) => stack.push(frame),
                }
            }
            None => {
                // Fix the in-memory representation for page tree nodes that violate the
                // spec.
                let finished = stack.pop()?;
                finished
                    .pages_dict
                    .set_for("Count", Number::new_int(finished.count));
                if stack.is_empty() {
                    return Some(finished.count);
                }
                visited_pages.remove(&dict_addr(&finished.pages_dict));
                returned = Some(finished.count);
            }
        }
    }
}

/// `FindPageIndex`
fn find_page_index(
    node: &Rc<Dictionary>,
    skip_count: &mut u32,
    objnum: u32,
    index: &mut i32,
    level: usize,
) -> i32 {
    if !node.key_exist("Kids") {
        if objnum == node.get_obj_num() {
            return *index;
        }

        if *skip_count != 0 {
            *skip_count -= 1;
        }

        *index = index.wrapping_add(1);
        return -1;
    }

    let Some(kid_list) = node.get_array_for("Kids") else {
        return -1;
    };

    if level >= MAX_PAGE_LEVEL {
        return -1;
    }

    // As in C++, where an `int` becomes a `size_t`: a negative count is a
    // very large one.
    let count = node.get_integer_for("Count") as isize as usize;
    if count <= *skip_count as usize {
        *skip_count -= count as u32;
        *index = index.wrapping_add(count as i32);
        return -1;
    }

    if count != 0 && count == kid_list.size() {
        for i in 0..count {
            let kid = to_reference(kid_list.get_object_at(i));
            if kid.is_some_and(|kid| kid.get_ref_obj_num() == objnum) {
                return (i64::from(*index) + i as i64) as i32;
            }
        }
    }

    for i in 0..kid_list.size() {
        let Some(kid) = kid_list.get_dict_at(i) else {
            continue;
        };
        if Rc::ptr_eq(&kid, node) {
            continue;
        }

        let found_index = find_page_index(&kid, skip_count, objnum, index, level + 1);
        if found_index >= 0 {
            return found_index;
        }
    }
    -1
}

/// `CPDF_Page::GetPageAttr` (core/fpdfapi/page/cpdf_page.cpp): the value
/// that a page has for `name`, which is its own or, for an attribute that
/// is inherited (/Resources, /MediaBox, /CropBox, /Rotate), that of the
/// nearest page tree node above it that has one. A page tree with a /Parent
/// loop ends the search.
pub fn get_page_attr(page_dict: &Rc<Dictionary>, name: impl AsByteStringView) -> Option<Object> {
    let name = name.as_byte_string_view();
    // The addresses of the dictionaries seen, and the dictionaries
    // themselves, so that no other one can get one of the addresses.
    let mut visited: BTreeSet<usize> = BTreeSet::new();
    let mut keep_alive: Vec<Rc<Dictionary>> = Vec::new();
    let mut page_dict = Some(Rc::clone(page_dict));
    while let Some(dict) = page_dict {
        if visited.contains(&dict_addr(&dict)) {
            break;
        }
        if let Some(obj) = dict.get_direct_object_for(name) {
            return Some(obj);
        }

        visited.insert(dict_addr(&dict));
        page_dict = dict.get_dict_for(PAGE_OBJECT_PARENT);
        keep_alive.push(dict);
    }
    None
}

/// `CPDF_Document::PageTreeData`
struct PageTreeData {
    // The dictionary being processed at this level.
    pages_dict: Rc<Dictionary>,
    // Index of the child being processed within the dictionary's /Kids array.
    child_index: usize,
}

impl PageTreeData {
    fn new(dict: Rc<Dictionary>) -> Self {
        PageTreeData {
            pages_dict: dict,
            child_index: 0,
        }
    }
}

/// `CPDF_Document`: a PDF document.
///
/// A document is always in an `Rc`: its parser and the data of other layers
/// refer back to it. Its indirect objects are in its
/// [`holder`](Self::holder), which is what PDFium's base class
/// `CPDF_IndirectObjectHolder` is; the most used methods of the holder are
/// repeated here.
///
/// ```no_run
/// use std::rc::Rc;
/// use fpdf_parser::Document;
/// use fxcrt::stream::FileAccessStream;
///
/// let file = Rc::new(FileAccessStream::create_from_filename("a.pdf").unwrap());
/// let doc = Document::new(None, None);
/// doc.load_doc(file, &"".into()).unwrap();
/// for i in 0..doc.get_page_count() {
///     if let Some(page) = doc.get_page_dictionary(i) {
///         println!("{:?}", page.get_rect_for("MediaBox"));
///     }
/// }
/// ```
pub struct Document {
    weak_self: Weak<Document>,
    holder: Rc<IndirectObjectHolder>,

    parser: RefCell<Option<Rc<Parser>>>,
    root_dict: RefCell<Option<Rc<Dictionary>>>,
    info_dict: RefCell<Option<Rc<Dictionary>>>,

    // Vector to keep track of the current position in the page tree. The index
    // in the vector corresponds to the level being described.
    tree_traversal: RefCell<Vec<PageTreeData>>,

    // True if the CPDF_Parser succeeded without having to rebuild the cross
    // reference table.
    has_valid_cross_reference_table: Cell<bool>,

    reached_max_page_level: Cell<bool>,
    // Index of the next page that will be traversed from the page tree.
    next_page_to_traverse: Cell<i32>,
    parsed_page_count: Cell<u32>,

    doc_render: Option<Rc<dyn RenderDataIface>>,
    doc_page: Option<Rc<dyn PageDataIface>>,
    codec_context: RefCell<Option<Rc<dyn Any>>>,
    links_context: RefCell<Option<Rc<dyn LinkListIface>>>,
    modified_apstream_ids: RefCell<BTreeSet<u32>>,
    // Page number to page's dict objnum.
    page_list: RefCell<Vec<u32>>,

    extension: RefCell<Option<Rc<dyn Extension>>>,
}

impl Document {
    /// `CPDF_Document::kPageMaxNum`
    pub const PAGE_MAX_NUM: i32 = 0xFFFFF;

    /// `CPDF_Document::IsValidPageObject`
    pub fn is_valid_page_object(obj: Option<&Object>) -> bool {
        // See ISO 32000-1:2008 spec, table 30.
        validate_dict_type(
            obj.and_then(Object::as_dictionary).map(|dict| &**dict),
            b"Page",
        )
    }

    /// `CPDF_Document(std::unique_ptr<RenderDataIface> pRenderData,
    /// std::unique_ptr<PageDataIface> pPageData)`: an empty document, to be
    /// loaded with [`load_doc`](Self::load_doc). PDFium needs both data
    /// objects; here a document that is only read through this crate can do
    /// without them.
    pub fn new(
        render_data: Option<Rc<dyn RenderDataIface>>,
        page_data: Option<Rc<dyn PageDataIface>>,
    ) -> Rc<Document> {
        let doc = Rc::new_cyclic(|weak_self: &Weak<Document>| {
            let holder = IndirectObjectHolder::new();
            let weak_doc = weak_self.clone();
            // `CPDF_Document::ParseIndirectObject`
            holder.set_parse_indirect_object(move |objnum| {
                weak_doc
                    .upgrade()?
                    .get_parser()?
                    .parse_indirect_object(objnum)
            });
            Document {
                weak_self: weak_self.clone(),
                holder,
                parser: RefCell::new(None),
                root_dict: RefCell::new(None),
                info_dict: RefCell::new(None),
                tree_traversal: RefCell::new(Vec::new()),
                has_valid_cross_reference_table: Cell::new(false),
                reached_max_page_level: Cell::new(false),
                next_page_to_traverse: Cell::new(0),
                parsed_page_count: Cell::new(0),
                doc_render: render_data,
                doc_page: page_data,
                codec_context: RefCell::new(None),
                links_context: RefCell::new(None),
                modified_apstream_ids: RefCell::new(BTreeSet::new()),
                page_list: RefCell::new(Vec::new()),
                extension: RefCell::new(None),
            }
        });
        if let Some(render_data) = &doc.doc_render {
            render_data.set_document(Rc::downgrade(&doc));
        }
        if let Some(page_data) = &doc.doc_page {
            page_data.set_document(Rc::downgrade(&doc));
        }
        doc
    }

    /// The indirect objects of the document: the `CPDF_IndirectObjectHolder`
    /// that a `CPDF_Document` is. This is what a [`Reference`] is made with.
    pub fn holder(&self) -> &Rc<IndirectObjectHolder> {
        &self.holder
    }

    /// `CPDF_IndirectObjectHolder::GetIndirectObject`
    pub fn get_indirect_object(&self, objnum: u32) -> Option<Object> {
        self.holder.get_indirect_object(objnum)
    }

    /// `CPDF_IndirectObjectHolder::GetOrParseIndirectObject`: the object
    /// with this number, parsed from the file the first time.
    pub fn get_or_parse_indirect_object(&self, objnum: u32) -> Option<Object> {
        self.holder.get_or_parse_indirect_object(objnum)
    }

    /// `CPDF_IndirectObjectHolder::AddIndirectObject`
    pub fn add_indirect_object(&self, obj: impl Into<Object>) -> u32 {
        self.holder.add_indirect_object(obj)
    }

    /// `CPDF_IndirectObjectHolder::GetLastObjNum`
    pub fn get_last_obj_num(&self) -> u32 {
        self.holder.get_last_obj_num()
    }

    /// `GetExtension`
    pub fn get_extension(&self) -> Option<Rc<dyn Extension>> {
        self.extension.borrow().clone()
    }

    /// `SetExtension`
    pub fn set_extension(&self, ext: Option<Rc<dyn Extension>>) {
        *self.extension.borrow_mut() = ext;
    }

    /// `GetParser`: the parser, once the document is being loaded.
    pub fn get_parser(&self) -> Option<Rc<Parser>> {
        self.parser.borrow().clone()
    }

    /// `GetRoot` and `GetMutableRoot`: the catalog.
    pub fn get_root(&self) -> Option<Rc<Dictionary>> {
        self.root_dict.borrow().clone()
    }

    /// `CPDF_Document::GetInfo`: the information dictionary, if the trailer
    /// refers to one.
    pub fn get_info(&self) -> Option<Rc<Dictionary>> {
        if let Some(info_dict) = self.info_dict.borrow().clone() {
            return Some(info_dict);
        }

        let parser = self.get_parser()?;

        let info_obj_num = parser.get_info_obj_num();
        if info_obj_num == 0 {
            return None;
        }

        let reference = Reference::new(Some(&self.holder), info_obj_num);
        let info_dict = to_dictionary(reference.get_direct());
        *self.info_dict.borrow_mut() = info_dict.clone();
        info_dict
    }

    /// `CPDF_Document::GetFileIdentifier`: the /ID of the trailer.
    pub fn get_file_identifier(&self) -> Option<Rc<Array>> {
        self.get_parser()?.get_id_array()
    }

    /// `CPDF_Document::TryInit`
    fn try_init_impl(&self) -> bool {
        let Some(parser) = self.get_parser() else {
            return false;
        };
        self.holder.set_last_obj_num(parser.get_last_obj_num());

        let root_obj = self
            .holder
            .get_or_parse_indirect_object(parser.get_root_obj_num());
        if let Some(root_obj) = root_obj {
            *self.root_dict.borrow_mut() = root_obj.get_dict();
        }

        self.load_pages();
        self.get_root().is_some() && self.get_page_count() > 0
    }

    /// `CPDF_Document::LoadDoc`: opens the file. An empty password is tried
    /// as the user password of an encrypted file.
    ///
    /// The errors are those of `CPDF_Parser::Error`: [`ParseError::Format`]
    /// if the file is not a PDF file or too damaged to be read (a file
    /// without pages too), [`ParseError::Password`] if it is encrypted and
    /// the password is wrong, [`ParseError::Handler`] if it is encrypted
    /// with another security handler than the standard one.
    /// [`ParseError::File`] is never returned by PDFium's parser itself (the
    /// layer above returns it when the file cannot be opened).
    pub fn load_doc(
        &self,
        file_access: Rc<dyn SeekableReadStream>,
        password: &ByteString,
    ) -> Result<(), ParseError> {
        let parser = self.get_or_make_parser();
        let result = parser.start_parse(file_access, password);
        self.handle_load_result(result)
    }

    /// `CPDF_Document::LoadLinearizedDoc`: as [`load_doc`](Self::load_doc),
    /// but a linearized file is opened with the cross references of its
    /// first page only.
    pub fn load_linearized_doc(
        &self,
        validator: Rc<ReadValidator>,
        password: &ByteString,
    ) -> Result<(), ParseError> {
        let parser = self.get_or_make_parser();
        let result = parser.start_linearized_parse(validator, password);
        self.handle_load_result(result)
    }

    /// `if (!parser_) SetParser(std::make_unique<CPDF_Parser>(this))`
    fn get_or_make_parser(&self) -> Rc<Parser> {
        if let Some(parser) = self.get_parser() {
            return parser;
        }
        let parsed_objects_holder: Weak<dyn ParsedObjectsHolder> = self.weak_self.clone();
        let parser = Rc::new(Parser::with_holder(
            Rc::clone(&self.holder),
            parsed_objects_holder,
        ));
        *self.parser.borrow_mut() = Some(Rc::clone(&parser));
        parser
    }

    /// `has_valid_cross_reference_table`: true if the parser succeeded
    /// without having to rebuild the cross reference table.
    pub fn has_valid_cross_reference_table(&self) -> bool {
        self.has_valid_cross_reference_table.get()
    }

    /// `CPDF_Document::LoadPages`
    pub fn load_pages(&self) {
        let linearized_header = self
            .get_parser()
            .and_then(|parser| parser.get_linearized_header());
        let Some(linearized_header) = linearized_header else {
            let count = self.retrieve_page_count();
            self.page_list.borrow_mut().resize(count.max(0) as usize, 0);
            return;
        };

        let objnum = linearized_header.get_first_page_obj_num();
        let first_page_num = linearized_header.get_first_page_no();
        let page_count = linearized_header.get_page_count();
        // Not in PDFium, which trusts the page count of the linearization
        // dictionary (any positive `int`) and makes a list of that size: a
        // count that no page tree may have is not used.
        let page_count_is_usable = i32::try_from(page_count).is_ok_and(|n| n < Self::PAGE_MAX_NUM);
        if !page_count_is_usable
            || !Self::is_valid_page_object(
                self.holder.get_or_parse_indirect_object(objnum).as_ref(),
            )
        {
            let count = self.retrieve_page_count();
            self.page_list.borrow_mut().resize(count.max(0) as usize, 0);
            return;
        }

        debug_assert!(first_page_num < page_count);
        let mut page_list = self.page_list.borrow_mut();
        page_list.resize(page_count as usize, 0);
        if let Some(slot) = page_list.get_mut(first_page_num as usize) {
            *slot = objnum;
        }
    }

    fn set_page_list_entry(&self, index: i64, objnum: u32) {
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        if let Some(slot) = self.page_list.borrow_mut().get_mut(index) {
            *slot = objnum;
        }
    }

    fn traversal_len(&self) -> usize {
        self.tree_traversal.borrow().len()
    }

    fn bump_child_index(&self, level: usize) {
        if let Some(data) = self.tree_traversal.borrow_mut().get_mut(level) {
            data.child_index += 1;
        }
    }

    /// `CPDF_Document::TraversePDFPages`. When this method is called,
    /// `tree_traversal[level]` exists.
    fn traverse_pdf_pages(
        &self,
        i_page: i32,
        n_pages_to_go: &mut i32,
        level: usize,
    ) -> Option<Rc<Dictionary>> {
        if *n_pages_to_go < 0 || self.reached_max_page_level.get() {
            return None;
        }

        let pages = Rc::clone(&self.tree_traversal.borrow().get(level)?.pages_dict);
        let Some(kid_list) = pages.get_array_for("Kids") else {
            self.tree_traversal.borrow_mut().pop();
            if *n_pages_to_go != 1 {
                return None;
            }
            if get_node_type(&pages) == NodeType::Branch {
                return None;
            }
            self.set_page_list_entry(i64::from(i_page), pages.get_obj_num());
            return Some(pages);
        };
        if level >= MAX_PAGE_LEVEL {
            self.tree_traversal.borrow_mut().pop();
            self.reached_max_page_level.set(true);
            return None;
        }
        let mut page: Option<Rc<Dictionary>> = None;
        let mut i = self.tree_traversal.borrow().get(level)?.child_index;
        while i < kid_list.size() {
            if *n_pages_to_go == 0 {
                break;
            }
            kid_list.convert_to_indirect_object_at(i, &self.holder);
            let Some(kid) = kid_list.get_dict_at(i) else {
                *n_pages_to_go -= 1;
                self.bump_child_index(level);
                i += 1;
                continue;
            };
            if Rc::ptr_eq(&kid, &pages) {
                self.bump_child_index(level);
                i += 1;
                continue;
            }
            if !kid.key_exist("Kids") {
                self.set_page_list_entry(
                    i64::from(i_page) - i64::from(*n_pages_to_go) + 1,
                    kid.get_obj_num(),
                );
                *n_pages_to_go -= 1;
                self.bump_child_index(level);
                if *n_pages_to_go == 0 {
                    page = Some(kid);
                    break;
                }
            } else {
                // If the vector has size level+1, the child is not in yet
                if self.traversal_len() == level + 1 {
                    self.tree_traversal
                        .borrow_mut()
                        .push(PageTreeData::new(kid));
                }
                // Now tree_traversal_[level+1] should exist and be equal to pKid.
                let page_kid = self.traverse_pdf_pages(i_page, n_pages_to_go, level + 1);
                // Check if child was completely processed, i.e. it popped itself out
                if self.traversal_len() == level + 1 {
                    self.bump_child_index(level);
                }
                // If child did not finish, no pages to go, or max level reached, end
                if self.traversal_len() != level + 1
                    || *n_pages_to_go == 0
                    || self.reached_max_page_level.get()
                {
                    page = page_kid;
                    break;
                }
            }
            i += 1;
        }
        let finished = self
            .tree_traversal
            .borrow()
            .get(level)
            .is_some_and(|data| data.child_index == kid_list.size());
        if finished {
            self.tree_traversal.borrow_mut().pop();
        }
        page
    }

    /// `CPDF_Document::ResetTraversal`
    fn reset_traversal(&self) {
        self.next_page_to_traverse.set(0);
        self.reached_max_page_level.set(false);
        self.tree_traversal.borrow_mut().clear();
    }

    /// `CPDF_Document::SetParser`
    pub fn set_parser(&self, parser: Parser) {
        debug_assert!(self.parser.borrow().is_none());
        *self.parser.borrow_mut() = Some(Rc::new(parser));
    }

    /// `CPDF_Document::HandleLoadResult`
    fn handle_load_result(&self, result: Result<(), ParseError>) -> Result<(), ParseError> {
        if result.is_ok() {
            let rebuilt = self
                .get_parser()
                .is_some_and(|parser| parser.xref_table_rebuilt());
            self.has_valid_cross_reference_table.set(!rebuilt);
        }
        result
    }

    /// `CPDF_Document::GetPagesDict` and `GetMutablePagesDict`: the root of
    /// the page tree.
    fn get_pages_dict(&self) -> Option<Rc<Dictionary>> {
        self.get_root()?.get_dict_for(CATALOG_PAGES)
    }

    /// `CPDF_Document::IsPageLoaded`
    pub fn is_page_loaded(&self, i_page: i32) -> bool {
        usize::try_from(i_page)
            .ok()
            .and_then(|index| self.page_list.borrow().get(index).copied())
            .is_some_and(|objnum| objnum != 0)
    }

    /// `CPDF_Document::GetPageDictionary` and `GetMutablePageDictionary`:
    /// the dictionary of the page with this index, from 0. `None` if there
    /// is no such page, which a damaged page tree can cause for an index
    /// below [`get_page_count`](Self::get_page_count).
    ///
    /// The object numbers of the pages found are kept, and the position in
    /// the page tree too, so going through the pages in order goes through
    /// the tree once.
    pub fn get_page_dictionary(&self, i_page: i32) -> Option<Rc<Dictionary>> {
        let index = usize::try_from(i_page).ok()?;
        let objnum = self.page_list.borrow().get(index).copied()?;
        if objnum != 0 {
            let result = to_dictionary(self.holder.get_or_parse_indirect_object(objnum));
            if result.is_some() {
                return result;
            }
        }

        let pages = self.get_pages_dict()?;

        if self.tree_traversal.borrow().is_empty() {
            self.reset_traversal();
            self.tree_traversal
                .borrow_mut()
                .push(PageTreeData::new(pages));
        }
        let mut n_pages_to_go = i_page - self.next_page_to_traverse.get() + 1;
        let page = self.traverse_pdf_pages(i_page, &mut n_pages_to_go, 0);
        self.next_page_to_traverse.set(i_page + 1);
        page
    }

    /// `CPDF_Document::SetPageObjNum`
    pub fn set_page_obj_num(&self, i_page: i32, obj_num: u32) {
        self.set_page_list_entry(i64::from(i_page), obj_num);
    }

    /// `CPDF_Document::GetOrCreateCodecContext`, as a slot: the JBig2
    /// context of the document belongs to the layer that decodes images,
    /// which keeps it here.
    pub fn get_codec_context(&self) -> Option<Rc<dyn Any>> {
        self.codec_context.borrow().clone()
    }

    /// Sets what [`get_codec_context`](Self::get_codec_context) returns.
    pub fn set_codec_context(&self, context: Option<Rc<dyn Any>>) {
        *self.codec_context.borrow_mut() = context;
    }

    /// `GetLinksContext`
    pub fn get_links_context(&self) -> Option<Rc<dyn LinkListIface>> {
        self.links_context.borrow().clone()
    }

    /// `SetLinksContext`
    pub fn set_links_context(&self, context: Option<Rc<dyn LinkListIface>>) {
        *self.links_context.borrow_mut() = context;
    }

    /// `CPDF_Document::CreateModifiedAPStream`: behaves like
    /// `NewIndirect<CPDF_Stream>(dict)`, but keeps track of the object number
    /// assigned to the newly created stream.
    pub fn create_modified_ap_stream(&self, dict: Rc<Dictionary>) -> Rc<Stream> {
        let stream = Stream::new(dict);
        let objnum = self.holder.add_indirect_object(&stream);
        self.modified_apstream_ids.borrow_mut().insert(objnum);
        stream
    }

    /// `CPDF_Document::IsModifiedAPStream`: returns whether
    /// `create_modified_ap_stream` created `stream`.
    pub fn is_modified_ap_stream(&self, stream: Option<&Stream>) -> bool {
        stream.is_some_and(|stream| {
            self.modified_apstream_ids
                .borrow()
                .contains(&stream.get_obj_num())
        })
    }

    /// `CPDF_Document::GetPageIndex`: the index of the page whose
    /// dictionary is the object `objnum`, or -1.
    pub fn get_page_index(&self, objnum: u32) -> i32 {
        let mut skip_count: u32 = 0;
        let mut skipped = false;
        {
            let page_list = self.page_list.borrow();
            for (i, &page_objnum) in page_list.iter().enumerate() {
                if page_objnum == objnum {
                    return i as i32;
                }

                if !skipped && page_objnum == 0 {
                    skip_count = i as u32;
                    skipped = true;
                }
            }
        }
        let Some(pages) = self.get_pages_dict() else {
            return -1;
        };

        let mut start_index = 0;
        let found_index = find_page_index(&pages, &mut skip_count, objnum, &mut start_index, 0);

        // Corrupt page tree may yield out-of-range results.
        let in_bounds =
            usize::try_from(found_index).is_ok_and(|index| index < self.page_list.borrow().len());
        if !in_bounds {
            return -1;
        }

        // Only update |page_list_| when |objnum| points to a /Page object.
        if Self::is_valid_page_object(self.holder.get_or_parse_indirect_object(objnum).as_ref()) {
            self.set_page_list_entry(i64::from(found_index), objnum);
        }
        found_index
    }

    /// `CPDF_Document::GetPageCount`: the number of pages, as the page tree
    /// says (see [`get_page_dictionary`](Self::get_page_dictionary)).
    pub fn get_page_count(&self) -> i32 {
        self.page_list.borrow().len() as i32
    }

    /// `CPDF_Document::RetrievePageCount`: retrieve page count information
    /// by getting count value from the tree nodes.
    fn retrieve_page_count(&self) -> i32 {
        let Some(pages) = self.get_pages_dict() else {
            return 0;
        };

        if !pages.key_exist("Kids") {
            return 1;
        }

        let mut visited_pages: BTreeSet<usize> = BTreeSet::new();
        visited_pages.insert(dict_addr(&pages));
        count_pages(pages, &mut visited_pages).unwrap_or(0)
    }

    /// `CPDF_Document::GetUserPermissions`: the permissions of an encrypted
    /// document (all of them if it is not encrypted, 0 if no file is
    /// loaded). When `get_owner_perms` is true, returns full permissions if
    /// unlocked by owner.
    pub fn get_user_permissions(&self, get_owner_perms: bool) -> u32 {
        match self.get_parser() {
            Some(parser) => parser.get_permissions(get_owner_perms),
            None => 0,
        }
    }

    /// `CPDF_Document::GetFontFileStreamAcc`
    pub fn get_font_file_stream_acc(&self, font_stream: Rc<Stream>) -> Option<Rc<StreamAcc>> {
        self.doc_page
            .as_ref()?
            .get_font_file_stream_acc(font_stream)
    }

    /// `CPDF_Document::MaybePurgeFontFileStreamAcc`
    pub fn maybe_purge_font_file_stream_acc(&self, stream_acc: Rc<StreamAcc>) {
        if let Some(doc_page) = &self.doc_page {
            doc_page.maybe_purge_font_file_stream_acc(stream_acc);
        }
    }

    /// `CPDF_Document::MaybePurgeImage`
    pub fn maybe_purge_image(&self, objnum: u32) {
        if let Some(doc_page) = &self.doc_page {
            doc_page.maybe_purge_image(objnum);
        }
    }

    /// `GetPageData`
    pub fn get_page_data(&self) -> Option<Rc<dyn PageDataIface>> {
        self.doc_page.clone()
    }

    /// `GetRenderData`
    pub fn get_render_data(&self) -> Option<Rc<dyn RenderDataIface>> {
        self.doc_render.clone()
    }

    /// `IncrementParsedPageCount`
    pub fn increment_parsed_page_count(&self) {
        self.parsed_page_count
            .set(self.parsed_page_count.get().wrapping_add(1));
    }

    /// `GetParsedPageCountForTesting`
    pub fn get_parsed_page_count_for_testing(&self) -> u32 {
        self.parsed_page_count.get()
    }

    /// `CPDF_Document::SetRootForTesting`
    pub fn set_root_for_testing(&self, root: Option<Rc<Dictionary>>) {
        *self.root_dict.borrow_mut() = root;
    }

    /// `CPDF_Document::ResizePageListForTesting`
    pub fn resize_page_list_for_testing(&self, size: usize) {
        self.page_list.borrow_mut().resize(size, 0);
    }
}

impl ParsedObjectsHolder for Document {
    fn try_init(&self) -> bool {
        self.try_init_impl()
    }
}

impl Drop for Document {
    /// `CPDF_Document::StockFontClearer::~StockFontClearer`
    fn drop(&mut self) {
        if let Some(doc_page) = &self.doc_page {
            doc_page.clear_stock_font();
        }
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/parser/cpdf_document_unittest.cpp

    use super::*;
    use crate::linearized_header::LinearizedHeader;
    use crate::object::Boolean;
    use crate::string::String as PdfString;
    use crate::test_support::open_document;

    const NUM_TEST_PAGES: i32 = 7;

    /// `doc->NewIndirect<CPDF_Dictionary>()`
    fn new_indirect_dictionary(doc: &Document) -> Rc<Dictionary> {
        let dict = Dictionary::new();
        doc.add_indirect_object(&dict);
        dict
    }

    fn create_page_tree_node(kids: Rc<Array>, doc: &Document, count: i32) -> Rc<Dictionary> {
        let new_objnum = doc.add_indirect_object(&kids);
        let page_node = new_indirect_dictionary(doc);
        page_node.set_for("Type", Name::new("Pages"));
        page_node.set_for("Kids", Reference::new(Some(doc.holder()), new_objnum));
        page_node.set_for("Count", Number::new_int(count));
        for i in 0..kids.size() {
            kids.get_dict_at(i).unwrap().set_for(
                "Parent",
                Reference::new(Some(doc.holder()), page_node.get_obj_num()),
            );
        }
        page_node
    }

    fn create_numbered_page(number: usize) -> Rc<Dictionary> {
        let page = Dictionary::new();
        page.set_for("Type", Name::new("Page"));
        page.set_for("PageNumbering", Number::new_int(number as i32));
        page
    }

    fn append_page(kids: &Array, doc: &Document, number: usize) {
        let objnum = doc.add_indirect_object(create_numbered_page(number));
        kids.append(Reference::new(Some(doc.holder()), objnum));
    }

    /// `CPDF_TestDocumentForPages`
    fn test_document_for_pages() -> Rc<Document> {
        let doc = Document::new(None, None);
        // Set up test
        let zero_to_two = Array::new();
        append_page(&zero_to_two, &doc, 0);
        append_page(&zero_to_two, &doc, 1);
        append_page(&zero_to_two, &doc, 2);
        let branch1 = create_page_tree_node(zero_to_two, &doc, 3);

        let zero_to_three = Array::new();
        zero_to_three.append(Reference::new(Some(doc.holder()), branch1.get_obj_num()));
        append_page(&zero_to_three, &doc, 3);
        let branch2 = create_page_tree_node(zero_to_three, &doc, 4);

        let four_five = Array::new();
        append_page(&four_five, &doc, 4);
        append_page(&four_five, &doc, 5);
        let branch3 = create_page_tree_node(four_five, &doc, 2);

        let just_six = Array::new();
        append_page(&just_six, &doc, 6);
        let branch4 = create_page_tree_node(just_six, &doc, 1);

        let all_pages = Array::new();
        all_pages.append(Reference::new(Some(doc.holder()), branch2.get_obj_num()));
        all_pages.append(Reference::new(Some(doc.holder()), branch3.get_obj_num()));
        all_pages.append(Reference::new(Some(doc.holder()), branch4.get_obj_num()));
        let pages_dict = create_page_tree_node(all_pages, &doc, NUM_TEST_PAGES);

        doc.set_root_for_testing(Some(new_indirect_dictionary(&doc)));
        doc.get_root().unwrap().set_for(
            CATALOG_PAGES,
            Reference::new(Some(doc.holder()), pages_dict.get_obj_num()),
        );
        doc.resize_page_list_for_testing(NUM_TEST_PAGES as usize);
        doc
    }

    /// `CPDF_TestDocumentForPages::SetTreeSize`
    fn set_tree_size(doc: &Document, size: i32) {
        doc.get_root()
            .unwrap()
            .set_for("Count", Number::new_int(size));
        doc.resize_page_list_for_testing(size as usize);
    }

    /// `CPDF_TestDocumentWithPageWithoutPageNum`: the document and its
    /// inlined page.
    fn test_document_with_page_without_page_num() -> (Rc<Document>, Rc<Dictionary>) {
        let doc = Document::new(None, None);
        // Set up test
        let all_pages = Array::new();
        append_page(&all_pages, &doc, 0);
        append_page(&all_pages, &doc, 1);
        // Page without pageNum.
        let inlined_page = create_numbered_page(2);
        all_pages.append(&inlined_page);
        let pages_dict = create_page_tree_node(all_pages, &doc, 3);
        doc.set_root_for_testing(Some(new_indirect_dictionary(&doc)));
        doc.get_root().unwrap().set_for(
            CATALOG_PAGES,
            Reference::new(Some(doc.holder()), pages_dict.get_obj_num()),
        );
        doc.resize_page_list_for_testing(3);
        (doc, inlined_page)
    }

    /// `CPDF_TestDocPagesWithoutKids`
    fn test_doc_pages_without_kids() -> Rc<Document> {
        let doc = Document::new(None, None);
        let pages_dict = new_indirect_dictionary(&doc);
        pages_dict.set_for("Type", Name::new("Pages"));
        pages_dict.set_for("Count", Number::new_int(3));
        doc.resize_page_list_for_testing(10);
        doc.set_root_for_testing(Some(new_indirect_dictionary(&doc)));
        doc.get_root().unwrap().set_for(
            CATALOG_PAGES,
            Reference::new(Some(doc.holder()), pages_dict.get_obj_num()),
        );
        doc
    }

    #[test]
    fn document_test_get_pages() {
        let document = test_document_for_pages();
        for i in 0..NUM_TEST_PAGES {
            let page = document.get_page_dictionary(i).unwrap();
            assert!(page.key_exist("PageNumbering"));
            assert_eq!(page.get_integer_for("PageNumbering"), i);
        }
        assert!(document.get_page_dictionary(NUM_TEST_PAGES).is_none());
    }

    #[test]
    fn document_test_get_page_without_obj_num_twice() {
        let (document, inlined_page) = test_document_with_page_without_page_num();
        let page = document.get_page_dictionary(2).unwrap();
        assert!(Rc::ptr_eq(&inlined_page, &page));

        let second_call_page = document.get_page_dictionary(2).unwrap();
        assert!(Rc::ptr_eq(&page, &second_call_page));
    }

    #[test]
    fn document_test_get_pages_reverse_order() {
        let document = test_document_for_pages();
        for i in (0..=6).rev() {
            let page = document.get_page_dictionary(i).unwrap();
            assert!(page.key_exist("PageNumbering"));
            assert_eq!(page.get_integer_for("PageNumbering"), i);
        }
        assert!(document.get_page_dictionary(NUM_TEST_PAGES).is_none());
    }

    #[test]
    fn document_test_get_pages_in_disorder() {
        let document = test_document_for_pages();

        let page = document.get_page_dictionary(1).unwrap();
        assert!(page.key_exist("PageNumbering"));
        assert_eq!(page.get_integer_for("PageNumbering"), 1);

        let page = document.get_page_dictionary(3).unwrap();
        assert!(page.key_exist("PageNumbering"));
        assert_eq!(page.get_integer_for("PageNumbering"), 3);

        assert!(document.get_page_dictionary(NUM_TEST_PAGES).is_none());

        let page = document.get_page_dictionary(6).unwrap();
        assert!(page.key_exist("PageNumbering"));
        assert_eq!(page.get_integer_for("PageNumbering"), 6);
    }

    #[test]
    fn document_test_is_valid_page_object() {
        let document = test_document_for_pages();

        let dict_type_name_page = Dictionary::new();
        dict_type_name_page.set_for("Type", Name::new("Page"));
        document.add_indirect_object(&dict_type_name_page);
        assert!(Document::is_valid_page_object(Some(&Object::from(
            &dict_type_name_page
        ))));

        let dict_type_string_page = Dictionary::new();
        dict_type_string_page.set_for("Type", PdfString::new("Page".into()));
        document.add_indirect_object(&dict_type_string_page);
        assert!(!Document::is_valid_page_object(Some(&Object::from(
            &dict_type_string_page
        ))));

        let dict_type_name_font = Dictionary::new();
        dict_type_name_font.set_for("Type", Name::new("Font"));
        document.add_indirect_object(&dict_type_name_font);
        assert!(!Document::is_valid_page_object(Some(&Object::from(
            &dict_type_name_font
        ))));

        let obj_no_type = new_indirect_dictionary(&document);
        assert!(!Document::is_valid_page_object(Some(&Object::from(
            &obj_no_type
        ))));
    }

    #[test]
    fn document_test_use_cached_page_obj_num_if_have_not_pages_dict() {
        // ObjNum can be added in CPDF_DataAvail::IsPageAvail(), and PagesDict may not
        // exist in this case, e.g. when hint table is used to page check in
        // CPDF_DataAvail.
        const PAGE_COUNT: i32 = 100;
        const TEST_PAGE_NUM: i32 = 33;

        let linearization_dict = Dictionary::new();
        let document = Document::new(None, None);
        {
            let first_page = create_numbered_page(0);
            let first_page_obj_num = document.add_indirect_object(&first_page) as i32;
            assert_ne!(first_page_obj_num, TEST_PAGE_NUM);

            linearization_dict.set_for("Linearized", Boolean::new(true));
            linearization_dict.set_for("N", Number::new_int(PAGE_COUNT));
            linearization_dict.set_for("O", Number::new_int(first_page_obj_num));

            let parser = Parser::new();
            parser.set_linearized_header_for_testing(Some(Box::new(LinearizedHeader::new(
                &linearization_dict,
                0,
            ))));
            document.set_parser(parser);
        }

        document.load_pages();
        assert_eq!(document.get_page_count(), PAGE_COUNT);
        let page_stub = new_indirect_dictionary(&document);
        let obj_num = page_stub.get_obj_num();

        assert!(!document.is_page_loaded(TEST_PAGE_NUM));
        assert!(document.get_page_dictionary(TEST_PAGE_NUM).is_none());

        document.set_page_obj_num(TEST_PAGE_NUM, obj_num);
        assert!(document.is_page_loaded(TEST_PAGE_NUM));
        assert!(Rc::ptr_eq(
            &page_stub,
            &document.get_page_dictionary(TEST_PAGE_NUM).unwrap()
        ));
    }

    #[test]
    fn document_test_count_greater_than_page_tree() {
        let document = test_document_for_pages();
        set_tree_size(&document, NUM_TEST_PAGES + 3);
        for i in 0..NUM_TEST_PAGES {
            assert!(document.get_page_dictionary(i).is_some());
        }
        for i in NUM_TEST_PAGES..NUM_TEST_PAGES + 4 {
            assert!(document.get_page_dictionary(i).is_none());
        }
        assert!(document.get_page_dictionary(NUM_TEST_PAGES - 1).is_some());
    }

    #[test]
    fn document_test_pages_without_kids() {
        // Set up a document with Pages dict without kids, and Count = 3
        let doc = test_doc_pages_without_kids();

        // Since there are no Page nodes in the Page Tree, GetPageDictionary() will
        // never return non-null.
        for i in 0..5 {
            assert!(doc.get_page_dictionary(i).is_none());
        }

        assert!(doc.get_page_dictionary(0).is_none());
    }

    // The tests below are not in PDFium's tests.

    #[test]
    fn page_indices_of_a_test_tree() {
        let document = test_document_for_pages();
        // Before any page is loaded the index is found in the tree.
        let page_4 = document.get_page_dictionary(4).unwrap();
        let fresh = test_document_for_pages();
        assert_eq!(fresh.get_page_index(page_4.get_obj_num()), 4);
        // Once loaded it is found in the list.
        for i in 0..NUM_TEST_PAGES {
            let page = document.get_page_dictionary(i).unwrap();
            assert_eq!(document.get_page_index(page.get_obj_num()), i);
        }
        // The page tree root is not a page.
        let pages = document.get_root().unwrap().get_dict_for("Pages").unwrap();
        assert_eq!(document.get_page_index(pages.get_obj_num()), -1);
        assert_eq!(document.get_page_index(12345), -1);
    }

    #[test]
    fn page_count_of_a_tree_without_counts_is_repaired() {
        let doc = Document::new(None, None);
        let kids = Array::new();
        // A page without /Type, and a branch without /Type and /Count that
        // has the root as a kid.
        let page = Dictionary::new();
        kids.append(Reference::new(
            Some(doc.holder()),
            doc.add_indirect_object(&page),
        ));
        let branch = new_indirect_dictionary(&doc);
        let branch_kids = Array::new();
        append_page(&branch_kids, &doc, 1);
        append_page(&branch_kids, &doc, 2);
        branch.set_for("Kids", &branch_kids);
        kids.append(Reference::new(Some(doc.holder()), branch.get_obj_num()));

        let pages = new_indirect_dictionary(&doc);
        pages.set_for("Kids", &kids);
        branch_kids.append(Reference::new(Some(doc.holder()), pages.get_obj_num()));
        kids.append(Reference::new(Some(doc.holder()), branch.get_obj_num()));

        doc.set_root_for_testing(Some(new_indirect_dictionary(&doc)));
        doc.get_root().unwrap().set_for(
            CATALOG_PAGES,
            Reference::new(Some(doc.holder()), pages.get_obj_num()),
        );
        doc.load_pages();

        // The branch is in /Kids twice: the second time its repaired /Count
        // is used.
        assert_eq!(doc.get_page_count(), 5);
        assert_eq!(pages.get_integer_for("Count"), 5);
        assert_eq!(branch.get_integer_for("Count"), 2);
        assert_eq!(page.get_name_for("Type"), "Page");
        assert_eq!(branch.get_name_for("Type"), "Pages");
        assert!(Rc::ptr_eq(&doc.get_page_dictionary(0).unwrap(), &page));
        assert_eq!(
            doc.get_page_dictionary(2)
                .unwrap()
                .get_integer_for("PageNumbering"),
            2
        );
    }

    #[test]
    fn a_very_deep_page_tree_is_counted_without_recursion() {
        let doc = Document::new(None, None);
        let pages = new_indirect_dictionary(&doc);
        let mut node = Rc::clone(&pages);
        for _ in 0..200_000 {
            let kid = Dictionary::new();
            let kids = Array::new();
            kids.append(&kid);
            node.set_for("Kids", &kids);
            node = kid;
        }
        doc.set_root_for_testing(Some(new_indirect_dictionary(&doc)));
        doc.get_root().unwrap().set_for(
            CATALOG_PAGES,
            Reference::new(Some(doc.holder()), pages.get_obj_num()),
        );
        doc.load_pages();
        assert_eq!(doc.get_page_count(), 1);
        // The tree is deeper than `kMaxPageLevel`: the page is not reached.
        assert!(doc.get_page_dictionary(0).is_none());

        // Take the chain apart from the top, so that dropping it does not
        // recurse either.
        let mut node = Some(pages);
        while let Some(dict) = node {
            node = dict
                .get_array_for("Kids")
                .and_then(|kids| kids.get_dict_at(0));
            dict.remove_for("Kids");
        }
    }

    #[test]
    fn inherited_page_attributes() {
        let doc = open_document("hello_world.pdf").unwrap();
        assert_eq!(doc.get_page_count(), 1);
        let page = doc.get_page_dictionary(0).unwrap();
        // /MediaBox is on the page tree node.
        assert!(!page.key_exist("MediaBox"));
        let media_box = get_page_attr(&page, "MediaBox").unwrap();
        let media_box = media_box.as_array().unwrap().get_rect();
        assert_eq!((media_box.right, media_box.top), (200.0, 200.0));
        assert!(get_page_attr(&page, "Resources").unwrap().is_dictionary());
        assert!(get_page_attr(&page, "Rotate").is_none());

        // A /Parent loop ends the search.
        let a = Dictionary::new();
        let b = Dictionary::new();
        a.set_for("Parent", &b);
        b.set_for("Parent", &a);
        assert!(get_page_attr(&a, "MediaBox").is_none());
        a.remove_for("Parent");
    }

    #[test]
    fn root_info_and_identifier_of_a_file() {
        let doc = open_document("hello_world.pdf").unwrap();
        let root = doc.get_root().unwrap();
        assert_eq!(root.get_name_for("Type"), "Catalog");
        assert_eq!(doc.get_page_index(3), 0);
        assert!(doc.is_page_loaded(0));
        assert!(doc.get_info().is_none());
        assert!(doc.get_file_identifier().is_none());
        assert_eq!(doc.get_user_permissions(false), 0xFFFF_FFFF);
        assert_eq!(Document::new(None, None).get_user_permissions(false), 0);

        let doc = open_document("annotation_stamp_with_ap.pdf").unwrap();
        let info = doc.get_info().unwrap();
        assert!(Rc::ptr_eq(&info, &doc.get_info().unwrap()));
        assert!(doc.get_parser().unwrap().is_xref_stream());
    }

    #[test]
    fn typed_slots_of_other_layers() {
        struct Links(u32);
        impl LinkListIface for Links {}

        struct PageData {
            cleared: Rc<Cell<bool>>,
            doc: RefCell<Weak<Document>>,
        }
        impl PageDataIface for PageData {
            fn clear_stock_font(&self) {
                self.cleared.set(true);
            }
            fn get_font_file_stream_acc(&self, font_stream: Rc<Stream>) -> Option<Rc<StreamAcc>> {
                Some(Rc::new(StreamAcc::new(font_stream)))
            }
            fn maybe_purge_font_file_stream_acc(&self, _stream_acc: Rc<StreamAcc>) {}
            fn maybe_purge_image(&self, _objnum: u32) {}
            fn set_document(&self, doc: Weak<Document>) {
                *self.doc.borrow_mut() = doc;
            }
        }

        let cleared = Rc::new(Cell::new(false));
        let page_data = Rc::new(PageData {
            cleared: Rc::clone(&cleared),
            doc: RefCell::new(Weak::new()),
        });
        let doc = Document::new(None, Some(page_data.clone()));
        assert!(Rc::ptr_eq(&page_data.doc.borrow().upgrade().unwrap(), &doc));
        assert!(doc.get_render_data().is_none());
        assert!(
            doc.get_font_file_stream_acc(Stream::new(Dictionary::new()))
                .is_some()
        );

        // The layer gets its own type back.
        let as_any: Rc<dyn Any> = doc.get_page_data().unwrap();
        assert!(as_any.downcast::<PageData>().is_ok());

        doc.set_links_context(Some(Rc::new(Links(7))));
        let links: Rc<dyn Any> = doc.get_links_context().unwrap();
        assert_eq!(links.downcast::<Links>().ok().unwrap().0, 7);

        let stream = doc.create_modified_ap_stream(Dictionary::new());
        assert!(doc.is_modified_ap_stream(Some(&stream)));
        assert!(!doc.is_modified_ap_stream(Some(&Stream::new(Dictionary::new()))));

        drop(doc);
        assert!(cleared.get());
    }
}
