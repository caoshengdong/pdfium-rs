// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fxcrt/xml/cfx_xmlparser.cpp, cfx_xmlparser.h,
// cfx_xmldocument.cpp, cfx_xmldocument.h, cfx_xmlnode.cpp, cfx_xmlnode.h,
// cfx_xmlelement.cpp, cfx_xmlelement.h, cfx_xmlinstruction.cpp,
// cfx_xmlinstruction.h, cfx_xmltext.h, cfx_xmlchardata.h,
// core/fxcrt/cfx_seekablestreamproxy.cpp, cfx_seekablestreamproxy.h

//! PDFium's XML parser and the tree it makes.
//!
//! This is part of core/fxcrt (core/fxcrt/xml). It is here because
//! [`crate::metadata`] needs it and the `fxcrt` crate does not have it; it
//! should move there.
//!
//! PDFium's nodes point at each other and belong to their
//! `CFX_XMLDocument`. Here the document holds the nodes, a node is named by
//! an [`XmlNodeId`], and [`XmlNode`], [`XmlElement`], [`XmlInstruction`] and
//! [`XmlText`] are views of a node in its document, with the methods of the
//! C++ classes. What changes a node is a method of [`XmlDocument`].
//!
//! The parser is not a conforming one, and is kept as it is: it reads what
//! PDFium reads and refuses what PDFium refuses. In particular the text is
//! decoded block by block (of 1024 bytes), so that a UTF-8 sequence across
//! the end of a block is lost, and the marks `--`, `[CDATA[`, `]]>` and
//! `-->` are looked for in the block only.
//!
//! One thing differs: a `WideString` holds any `wchar_t`, a `String` only
//! Unicode scalar values. The two halves of a surrogate pair of a UTF-16
//! stream, which PDFium keeps as two `wchar_t`, are one character here, and
//! what is no scalar value (a single surrogate, a value above U+10FFFF from
//! a long UTF-8 sequence) is U+FFFD.
//!
//! Left out: `Save` and `Clone` of the nodes, the editing of the tree other
//! than `AppendLastChild` (`InsertChildNode`, `RemoveChild` and the other
//! methods of `TreeNode`), and `CFX_XMLDocument::AppendNodesFrom`, which XFA
//! uses.

use std::collections::BTreeMap;
use std::rc::Rc;

use fxcrt::extension::fxsys_iswspace;
use fxcrt::safe_types::FileSize;
use fxcrt::stream::SeekableReadStream;

// --- CFX_SeekableStreamProxy ---------------------------------------------

/// The code pages that `CFX_SeekableStreamProxy` tells apart. Any other is
/// one it cannot read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodePage {
    /// `FX_GetACP()`, what a stream without a byte order mark has until it
    /// is told otherwise.
    DefAnsi,
    Utf8,
    Utf16Le,
    Utf16Be,
}

/// `UTF8Decode` of cfx_seekablestreamproxy.cpp. Returns the number of
/// `wchar_t` written to `dst`, which is as long as `src`, so that all of
/// `src` is read. Invalid sequences are silently not output.
fn utf8_decode(src: &[u8], dst: &mut [u32]) -> usize {
    let mut code: u32 = 0;
    let mut pending = 0;
    let mut dst_num = 0;
    for &byte in src {
        if dst_num >= dst.len() {
            break;
        }
        if byte < 0x80 {
            pending = 0;
            dst[dst_num] = u32::from(byte);
            dst_num += 1;
        } else if byte < 0xc0 {
            if pending < 1 {
                continue;
            }

            code <<= 6;
            code |= u32::from(byte & 0x3f);
            pending -= 1;
            if pending == 0 {
                dst[dst_num] = code;
                dst_num += 1;
            }
        } else if byte < 0xe0 {
            pending = 1;
            code = u32::from(byte & 0x1f);
        } else if byte < 0xf0 {
            pending = 2;
            code = u32::from(byte & 0x0f);
        } else if byte < 0xf8 {
            pending = 3;
            code = u32::from(byte & 0x07);
        } else if byte < 0xfc {
            pending = 4;
            code = u32::from(byte & 0x03);
        } else if byte < 0xfe {
            pending = 5;
            code = u32::from(byte & 0x01);
        }
    }
    dst_num
}

/// `CFX_SeekableStreamProxy`: reads a stream of bytes as `wchar_t`.
struct SeekableStreamProxy {
    code_page: CodePage,
    bom_length: usize,
    position: FileSize,
    stream: Rc<dyn SeekableReadStream>,
}

impl SeekableStreamProxy {
    /// `CFX_SeekableStreamProxy(stream)`: looks for a byte order mark.
    fn new(stream: Rc<dyn SeekableReadStream>) -> Self {
        let mut proxy = SeekableStreamProxy {
            code_page: CodePage::DefAnsi,
            bom_length: 0,
            position: 0,
            stream,
        };

        let mut leading_bytes = [0u8; 3];
        proxy.read_data(&mut leading_bytes);

        // `DetectByteOrderMark`
        if leading_bytes == [0xEF, 0xBB, 0xBF] {
            proxy.code_page = CodePage::Utf8;
            proxy.bom_length = 3;
        } else if leading_bytes[..2] == [0xFE, 0xFF] {
            proxy.code_page = CodePage::Utf16Be;
            proxy.bom_length = 2;
        } else if leading_bytes[..2] == [0xFF, 0xFE] {
            proxy.code_page = CodePage::Utf16Le;
            proxy.bom_length = 2;
        }

        // `Seek(From::Begin, bom_length_)`
        proxy.position = (proxy.bom_length as FileSize).clamp(0, proxy.get_size().max(0));
        proxy
    }

    /// `GetSize`
    fn get_size(&self) -> FileSize {
        self.stream.get_size()
    }

    /// `IsEOF`
    fn is_eof(&self) -> bool {
        self.position >= self.get_size()
    }

    /// `GetCodePage`
    fn get_code_page(&self) -> CodePage {
        self.code_page
    }

    /// `SetCodePage`: a byte order mark is not overruled.
    fn set_code_page(&mut self, code_page: CodePage) {
        if self.bom_length > 0 {
            return;
        }
        self.code_page = code_page;
    }

    /// `ReadData`
    fn read_data(&mut self, buffer: &mut [u8]) -> usize {
        let remaining = usize::try_from(self.get_size().saturating_sub(self.position)).unwrap_or(0);
        let read_size = buffer.len().min(remaining);
        if read_size == 0 {
            return 0;
        }
        if !self
            .stream
            .read_block_at_offset(&mut buffer[..read_size], self.position)
        {
            return 0;
        }
        match FileSize::try_from(read_size)
            .ok()
            .and_then(|read_size| self.position.checked_add(read_size))
        {
            Some(new_pos) => {
                self.position = new_pos;
                read_size
            }
            None => 0,
        }
    }

    /// `ReadBlock`: returns the number of `wchar_t` elements placed into
    /// `buffer`.
    fn read_block(&mut self, buffer: &mut [u32]) -> usize {
        if buffer.is_empty() {
            return 0;
        }
        if self.code_page == CodePage::Utf16Le || self.code_page == CodePage::Utf16Be {
            let bytes_to_read = buffer.len().saturating_mul(2);
            let mut byte_buf = vec![0u8; bytes_to_read];
            let bytes_read = self.read_data(&mut byte_buf);
            let elements = bytes_read / 2;
            let (pairs, _) = byte_buf[..elements * 2].as_chunks::<2>();
            for (unit, &pair) in buffer.iter_mut().zip(pairs) {
                *unit = u32::from(if self.code_page == CodePage::Utf16Be {
                    u16::from_be_bytes(pair)
                } else {
                    u16::from_le_bytes(pair)
                });
            }
            return elements;
        }
        let remaining = usize::try_from(self.get_size().saturating_sub(self.position)).unwrap_or(0);
        let bytes_to_read = buffer.len().min(remaining);
        if bytes_to_read == 0 {
            return 0;
        }
        let mut byte_buf = vec![0u8; bytes_to_read];
        let bytes_read = self.read_data(&mut byte_buf);
        if self.code_page != CodePage::Utf8 {
            return 0;
        }
        // All of what was read is decoded: `buffer` has room for it.
        utf8_decode(&byte_buf[..bytes_read], buffer)
    }
}

// --- The nodes -------------------------------------------------------------

/// `CFX_XMLNode::Type`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum XmlNodeType {
    Instruction = 0,
    Element,
    Text,
    CharData,
}

/// The name of a node in its [`XmlDocument`]: what a `CFX_XMLNode*` is in
/// PDFium.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct XmlNodeId(usize);

#[derive(Debug, Clone)]
enum NodeData {
    /// `CFX_XMLInstruction`
    Instruction {
        name: String,
        target_data: Vec<String>,
    },
    /// `CFX_XMLElement`
    Element {
        name: String,
        attrs: BTreeMap<String, String>,
    },
    /// `CFX_XMLText`
    Text(String),
    /// `CFX_XMLCharData`
    CharData(String),
}

/// A node with what `TreeNode` keeps of it.
#[derive(Debug, Clone)]
struct NodeEntry {
    data: NodeData,
    parent: Option<usize>,
    first_child: Option<usize>,
    last_child: Option<usize>,
    next_sibling: Option<usize>,
    prev_sibling: Option<usize>,
}

/// `CFX_XMLDocument`: the nodes of an XML text. Its root is an element
/// named "root", whose children are what the text has at its top.
#[derive(Debug, Clone)]
pub struct XmlDocument {
    nodes: Vec<NodeEntry>,
}

impl Default for XmlDocument {
    fn default() -> Self {
        Self::new()
    }
}

impl XmlDocument {
    /// `CFX_XMLDocument()`
    pub fn new() -> Self {
        let mut doc = XmlDocument { nodes: Vec::new() };
        doc.create_element("root");
        doc
    }

    /// `CFX_XMLDocument::GetRoot`
    pub fn get_root(&self) -> XmlElement<'_> {
        XmlElement(XmlNode {
            doc: self,
            index: 0,
        })
    }

    /// The node that `id` names; `None` for the name of a node of another
    /// document that this one has no node for.
    pub fn node(&self, id: XmlNodeId) -> Option<XmlNode<'_>> {
        (id.0 < self.nodes.len()).then_some(XmlNode {
            doc: self,
            index: id.0,
        })
    }

    fn create_node(&mut self, data: NodeData) -> XmlNodeId {
        self.nodes.push(NodeEntry {
            data,
            parent: None,
            first_child: None,
            last_child: None,
            next_sibling: None,
            prev_sibling: None,
        });
        XmlNodeId(self.nodes.len() - 1)
    }

    /// `CreateNode<CFX_XMLElement>(name)`
    pub fn create_element(&mut self, name: &str) -> XmlNodeId {
        self.create_node(NodeData::Element {
            name: name.to_owned(),
            attrs: BTreeMap::new(),
        })
    }

    /// `CreateNode<CFX_XMLInstruction>(target)`
    pub fn create_instruction(&mut self, target: &str) -> XmlNodeId {
        self.create_node(NodeData::Instruction {
            name: target.to_owned(),
            target_data: Vec::new(),
        })
    }

    /// `CreateNode<CFX_XMLText>(text)`
    pub fn create_text(&mut self, text: &str) -> XmlNodeId {
        self.create_node(NodeData::Text(text.to_owned()))
    }

    /// `CreateNode<CFX_XMLCharData>(text)`
    pub fn create_char_data(&mut self, text: &str) -> XmlNodeId {
        self.create_node(NodeData::CharData(text.to_owned()))
    }

    /// `TreeNode::RemoveChild`
    fn remove_child(&mut self, parent: usize, child: usize) {
        let (prev, next) = (
            self.nodes[child].prev_sibling,
            self.nodes[child].next_sibling,
        );
        match next {
            Some(next) => self.nodes[next].prev_sibling = prev,
            None => self.nodes[parent].last_child = prev,
        }
        match prev {
            Some(prev) => self.nodes[prev].next_sibling = next,
            None => self.nodes[parent].first_child = next,
        }
        let child = &mut self.nodes[child];
        child.parent = None;
        child.next_sibling = None;
        child.prev_sibling = None;
    }

    /// `TreeNode::AppendLastChild`: makes `child` the last child of
    /// `parent`. A child of another node is taken from it. Nothing is done
    /// with a name that is not of this document, or if `child` is `parent`
    /// or one of its ancestors, which PDFium does not allow.
    pub fn append_last_child(&mut self, parent: XmlNodeId, child: XmlNodeId) {
        let (parent, child) = (parent.0, child.0);
        if parent >= self.nodes.len() || child >= self.nodes.len() {
            return;
        }
        let mut ancestor = Some(parent);
        while let Some(index) = ancestor {
            if index == child {
                return;
            }
            ancestor = self.nodes[index].parent;
        }

        if let Some(old_parent) = self.nodes[child].parent {
            self.remove_child(old_parent, child);
        }
        self.append_new_child(parent, child);
    }

    /// `AppendLastChild` for a child that has no parent and is not an
    /// ancestor of `parent`.
    fn append_new_child(&mut self, parent: usize, child: usize) {
        self.nodes[child].parent = Some(parent);
        match self.nodes[parent].last_child {
            Some(last) => {
                self.nodes[last].next_sibling = Some(child);
                self.nodes[child].prev_sibling = Some(last);
            }
            None => self.nodes[parent].first_child = Some(child),
        }
        self.nodes[parent].last_child = Some(child);
    }

    /// `CFX_XMLElement::SetAttribute`. Nothing is done for a node that is
    /// not an element.
    pub fn set_attribute(&mut self, element: XmlNodeId, name: &str, value: &str) {
        if let Some(NodeEntry {
            data: NodeData::Element { attrs, .. },
            ..
        }) = self.nodes.get_mut(element.0)
        {
            attrs.insert(name.to_owned(), value.to_owned());
        }
    }

    /// `CFX_XMLElement::RemoveAttribute`
    pub fn remove_attribute(&mut self, element: XmlNodeId, name: &str) {
        if let Some(NodeEntry {
            data: NodeData::Element { attrs, .. },
            ..
        }) = self.nodes.get_mut(element.0)
        {
            attrs.remove(name);
        }
    }

    /// `CFX_XMLInstruction::AppendData`. Nothing is done for a node that is
    /// not an instruction.
    pub fn append_data(&mut self, instruction: XmlNodeId, data: &str) {
        if let Some(NodeEntry {
            data: NodeData::Instruction { target_data, .. },
            ..
        }) = self.nodes.get_mut(instruction.0)
        {
            target_data.push(data.to_owned());
        }
    }

    /// `CFX_XMLText::SetText`. Nothing is done for a node that is neither
    /// text nor character data.
    pub fn set_text(&mut self, text_node: XmlNodeId, text: &str) {
        if let Some(NodeEntry {
            data: NodeData::Text(old) | NodeData::CharData(old),
            ..
        }) = self.nodes.get_mut(text_node.0)
        {
            *old = text.to_owned();
        }
    }
}

/// `CFX_XMLNode`: a node of an [`XmlDocument`].
#[derive(Debug, Clone, Copy)]
pub struct XmlNode<'a> {
    doc: &'a XmlDocument,
    index: usize,
}

impl PartialEq for XmlNode<'_> {
    /// Whether the two are the same node, as two `CFX_XMLNode*` are.
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.doc, other.doc) && self.index == other.index
    }
}

impl Eq for XmlNode<'_> {}

impl<'a> XmlNode<'a> {
    fn entry(&self) -> &'a NodeEntry {
        &self.doc.nodes[self.index]
    }

    fn at(&self, index: Option<usize>) -> Option<XmlNode<'a>> {
        index.map(|index| XmlNode {
            doc: self.doc,
            index,
        })
    }

    /// The name of the node in its document.
    pub fn id(&self) -> XmlNodeId {
        XmlNodeId(self.index)
    }

    /// `CFX_XMLNode::GetType`
    pub fn get_type(&self) -> XmlNodeType {
        match self.entry().data {
            NodeData::Instruction { .. } => XmlNodeType::Instruction,
            NodeData::Element { .. } => XmlNodeType::Element,
            NodeData::Text(_) => XmlNodeType::Text,
            NodeData::CharData(_) => XmlNodeType::CharData,
        }
    }

    /// `TreeNode::GetParent`
    pub fn get_parent(&self) -> Option<XmlNode<'a>> {
        self.at(self.entry().parent)
    }

    /// `TreeNode::GetFirstChild`
    pub fn get_first_child(&self) -> Option<XmlNode<'a>> {
        self.at(self.entry().first_child)
    }

    /// `TreeNode::GetLastChild`
    pub fn get_last_child(&self) -> Option<XmlNode<'a>> {
        self.at(self.entry().last_child)
    }

    /// `TreeNode::GetNextSibling`
    pub fn get_next_sibling(&self) -> Option<XmlNode<'a>> {
        self.at(self.entry().next_sibling)
    }

    /// `TreeNode::GetPrevSibling`
    pub fn get_prev_sibling(&self) -> Option<XmlNode<'a>> {
        self.at(self.entry().prev_sibling)
    }

    /// `CFX_XMLNode::GetRoot`: the ancestor that has no parent; the node
    /// itself if it has none.
    pub fn get_root(&self) -> XmlNode<'a> {
        let mut node = *self;
        while let Some(parent) = node.get_parent() {
            node = parent;
        }
        node
    }

    /// `ToXMLElement`
    pub fn as_element(&self) -> Option<XmlElement<'a>> {
        (self.get_type() == XmlNodeType::Element).then_some(XmlElement(*self))
    }

    /// `ToXMLInstruction`
    pub fn as_instruction(&self) -> Option<XmlInstruction<'a>> {
        (self.get_type() == XmlNodeType::Instruction).then_some(XmlInstruction(*self))
    }

    /// `ToXMLText`: text and character data.
    pub fn as_text(&self) -> Option<XmlText<'a>> {
        matches!(self.get_type(), XmlNodeType::Text | XmlNodeType::CharData)
            .then_some(XmlText(*self))
    }

    /// `ToXMLCharData`
    pub fn as_char_data(&self) -> Option<XmlText<'a>> {
        (self.get_type() == XmlNodeType::CharData).then_some(XmlText(*self))
    }
}

/// `CFX_XMLElement`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XmlElement<'a>(XmlNode<'a>);

impl<'a> XmlElement<'a> {
    /// The element as a node.
    pub fn node(&self) -> XmlNode<'a> {
        self.0
    }

    fn attrs(&self) -> &'a BTreeMap<String, String> {
        static EMPTY: BTreeMap<String, String> = BTreeMap::new();
        match &self.0.entry().data {
            NodeData::Element { attrs, .. } => attrs,
            _ => &EMPTY,
        }
    }

    /// `CFX_XMLElement::GetName`
    pub fn get_name(&self) -> &'a str {
        match &self.0.entry().data {
            NodeData::Element { name, .. } => name,
            _ => "",
        }
    }

    /// `CFX_XMLElement::GetAttributes`
    pub fn get_attributes(&self) -> &'a BTreeMap<String, String> {
        self.attrs()
    }

    /// `CFX_XMLElement::HasAttribute`
    pub fn has_attribute(&self, name: &str) -> bool {
        self.attrs().contains_key(name)
    }

    /// `CFX_XMLElement::GetAttribute`: empty without such an attribute.
    pub fn get_attribute(&self, name: &str) -> String {
        self.attrs().get(name).cloned().unwrap_or_default()
    }

    /// `CFX_XMLElement::GetFirstChildNamed`
    pub fn get_first_child_named(&self, name: &str) -> Option<XmlElement<'a>> {
        self.get_nth_child_named(name, 0)
    }

    /// `CFX_XMLElement::GetNthChildNamed`
    pub fn get_nth_child_named(&self, name: &str, mut idx: usize) -> Option<XmlElement<'a>> {
        let mut child = self.0.get_first_child();
        while let Some(node) = child {
            child = node.get_next_sibling();
            let Some(elem) = node.as_element() else {
                continue;
            };
            if elem.get_name() != name {
                continue;
            }
            if idx == 0 {
                return Some(elem);
            }

            idx -= 1;
        }
        None
    }

    /// `CFX_XMLElement::GetLocalTagName`
    pub fn get_local_tag_name(&self) -> &'a str {
        let name = self.get_name();
        match name.find(':') {
            Some(pos) => &name[pos + 1..],
            None => name,
        }
    }

    /// `CFX_XMLElement::GetNamespacePrefix`
    pub fn get_namespace_prefix(&self) -> &'a str {
        let name = self.get_name();
        match name.find(':') {
            Some(pos) => &name[..pos],
            None => "",
        }
    }

    /// `CFX_XMLElement::GetNamespaceURI`
    pub fn get_namespace_uri(&self) -> String {
        let prefix = self.get_namespace_prefix();
        let attr = if prefix.is_empty() {
            "xmlns".to_owned()
        } else {
            format!("xmlns:{prefix}")
        };
        let mut node = Some(self.0);
        while let Some(element) = node.and_then(|node| node.as_element()) {
            if !element.has_attribute(&attr) {
                node = element.0.get_parent();
                continue;
            }
            return element.get_attribute(&attr);
        }
        String::new()
    }

    /// `CFX_XMLElement::GetTextData`: the text and the character data that
    /// are children of the element.
    pub fn get_text_data(&self) -> String {
        let mut buffer = String::new();
        let mut child = self.0.get_first_child();
        while let Some(node) = child {
            if let Some(text) = node.as_text() {
                buffer += text.get_text();
            }
            child = node.get_next_sibling();
        }
        buffer
    }
}

/// `CFX_XMLInstruction`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XmlInstruction<'a>(XmlNode<'a>);

impl<'a> XmlInstruction<'a> {
    /// The instruction as a node.
    pub fn node(&self) -> XmlNode<'a> {
        self.0
    }

    fn name(&self) -> &'a str {
        match &self.0.entry().data {
            NodeData::Instruction { name, .. } => name,
            _ => "",
        }
    }

    /// `CFX_XMLInstruction::IsOriginalXFAVersion`
    pub fn is_original_xfa_version(&self) -> bool {
        self.name() == "originalXFAVersion"
    }

    /// `CFX_XMLInstruction::IsAcrobat`
    pub fn is_acrobat(&self) -> bool {
        self.name() == "acrobat"
    }

    /// `CFX_XMLInstruction::GetTargetData`
    pub fn get_target_data(&self) -> &'a [String] {
        match &self.0.entry().data {
            NodeData::Instruction { target_data, .. } => target_data,
            _ => &[],
        }
    }
}

/// `CFX_XMLText`, and `CFX_XMLCharData`, which is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XmlText<'a>(XmlNode<'a>);

impl<'a> XmlText<'a> {
    /// The text as a node.
    pub fn node(&self) -> XmlNode<'a> {
        self.0
    }

    /// `CFX_XMLText::GetText`
    pub fn get_text(&self) -> &'a str {
        match &self.0.entry().data {
            NodeData::Text(text) | NodeData::CharData(text) => text,
            _ => "",
        }
    }
}

// --- CFX_XMLParser ---------------------------------------------------------

/// `kMaxCharRange`
const MAX_CHAR_RANGE: u32 = 0x10ffff;

/// `IsXMLWhiteSpace`
fn is_xml_white_space(ch: u32) -> bool {
    ch == 0x20 || ch == 0x0A || ch == 0x0D || ch == 0x09
}

/// `kXMLNameChars`: start, end, and whether a name can start with one.
const XML_NAME_CHARS: [(u16, u16, bool); 20] = [
    (0x2D, 0x2E, false), // '-' to '.'
    (0x30, 0x39, false), // '0' to '9'
    (0x3A, 0x3A, false), // ':'
    (0x41, 0x5A, true),  // 'A' to 'Z'
    (0x5F, 0x5F, true),  // '_'
    (0x61, 0x7A, true),  // 'a' to 'z'
    (0xB7, 0xB7, false),
    (0xC0, 0xD6, true),
    (0xD8, 0xF6, true),
    (0xF8, 0x02FF, true),
    (0x0300, 0x036F, false),
    (0x0370, 0x037D, true),
    (0x037F, 0x1FFF, true),
    (0x200C, 0x200D, true),
    (0x203F, 0x2040, false),
    (0x2070, 0x218F, true),
    (0x2C00, 0x2FEF, true),
    (0x3001, 0xD7FF, true),
    (0xF900, 0xFDCF, true),
    (0xFDF0, 0xFFFD, true),
];

/// A `WideString` of the parser as a `String`, see the module.
fn wide_to_string(text: &[u32]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let unit = text[i];
        i += 1;
        if (0xD800..0xDC00).contains(&unit)
            && text
                .get(i)
                .is_some_and(|low| (0xDC00..0xE000).contains(low))
        {
            let code_point = 0x10000 + ((unit - 0xD800) << 10) + (text[i] - 0xDC00);
            i += 1;
            out.push(char::from_u32(code_point).unwrap_or(char::REPLACEMENT_CHARACTER));
            continue;
        }
        out.push(char::from_u32(unit).unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    out
}

/// Whether the `wchar_t`s at the start of `view` are the ASCII text
/// `that`: `view.First(that.len()).EqualsASCII(that)`.
fn starts_with_ascii(view: &[u32], that: &[u8]) -> bool {
    view.len() >= that.len() && view.iter().zip(that).all(|(&wc, &c)| wc == u32::from(c))
}

/// `view.First(that.len()).EqualsASCIINoCase(that)`
fn starts_with_ascii_no_case(view: &[u32], that: &[u8]) -> bool {
    view.len() >= that.len()
        && view.iter().zip(that).all(|(&wc, &c)| {
            u8::try_from(wc).is_ok_and(|wc| wc.is_ascii() && wc.eq_ignore_ascii_case(&c))
        })
}

/// `FDE_XmlSyntaxState`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum XmlSyntaxState {
    Text,
    Node,
    Target,
    Tag,
    AttriName,
    AttriEqualSign,
    AttriQuotation,
    AttriValue,
    CloseInstruction,
    BreakElement,
    CloseElement,
    SkipDeclNode,
    SkipComment,
    SkipCommentOrDecl,
    SkipCData,
    TargetData,
}

/// What the state `SkipDeclNode` does when it comes to the character that
/// it skips to: it goes on with the text, or skips to what it skipped to
/// before.
fn skipped_to(
    character_to_skip_too_stack: &mut Vec<u32>,
    current_parser_state: &mut XmlSyntaxState,
    current_character_to_skip_to: &mut u32,
) {
    character_to_skip_too_stack.pop();
    match character_to_skip_too_stack.last() {
        None => *current_parser_state = XmlSyntaxState::Text,
        Some(&top) => *current_character_to_skip_to = top,
    }
}

/// `CFX_XMLParser`
pub struct XmlParser {
    /// The node that is being read, in the document that `parse` makes.
    current_node: usize,
    stream: SeekableStreamProxy,
    current_text: Vec<u32>,
    xml_plane_size: usize,
    entity_start: Option<usize>,
}

impl XmlParser {
    /// `CFX_XMLParser::IsXMLNameChar`: whether a name can have the
    /// character, as its first one if `first_char`.
    pub fn is_xml_name_char(ch: impl Into<u32>, first_char: bool) -> bool {
        let ch: u32 = ch.into();
        let index = XML_NAME_CHARS.partition_point(|&(_, end, _)| u32::from(end) < ch);
        XML_NAME_CHARS
            .get(index)
            .is_some_and(|&(start, _, start_char)| {
                ch >= u32::from(start) && (!first_char || start_char)
            })
    }

    /// `CFX_XMLParser(stream)`. A stream that starts with a byte order mark
    /// of UTF-16 or UTF-8 is read as that, any other as UTF-8.
    pub fn new(stream: Rc<dyn SeekableReadStream>) -> Self {
        let mut proxy = SeekableStreamProxy::new(stream);
        let code_page = proxy.get_code_page();
        if code_page != CodePage::Utf16Le
            && code_page != CodePage::Utf16Be
            && code_page != CodePage::Utf8
        {
            proxy.set_code_page(CodePage::Utf8);
        }

        // PDFium does not allow a stream of a negative size.
        let size = usize::try_from(proxy.get_size()).unwrap_or(0);
        XmlParser {
            current_node: 0,
            stream: proxy,
            current_text: Vec::new(),
            xml_plane_size: 1024.min(size),
            entity_start: None,
        }
    }

    /// `CFX_XMLParser::Parse`: the document, or `None` for a text that the
    /// parser refuses. A text that ends early is not refused.
    pub fn parse(&mut self) -> Option<XmlDocument> {
        let mut doc = XmlDocument::new();
        self.current_node = 0;
        let parsed = self.do_syntax_parse(&mut doc);
        self.current_node = 0;
        parsed.then_some(doc)
    }

    /// `current_node_->AppendLastChild(node)`
    fn append_to_current(&self, doc: &mut XmlDocument, node: XmlNodeId) {
        // The node is new.
        doc.append_new_child(self.current_node, node.0);
    }

    /// `CFX_XMLParser::DoSyntaxParse`
    fn do_syntax_parse(&mut self, doc: &mut XmlDocument) -> bool {
        if self.xml_plane_size == 0 {
            return false;
        }

        let mut current_buffer_idx = 0;
        let mut buffer_size = 0;

        // One more than is read into, for the NUL. What a short block does
        // not overwrite stays, and is seen by the states that look ahead.
        let mut buffer = vec![0u32; self.xml_plane_size + 1];

        let mut character_to_skip_too_stack: Vec<u32> = Vec::new();
        let mut node_type_stack: Vec<XmlNodeType> = Vec::new();
        let mut current_attribute_name = String::new();
        let mut current_parser_state = XmlSyntaxState::Text;
        let mut current_quote_character = 0;
        let mut current_character_to_skip_to = 0;

        const LT: u32 = '<' as u32;
        const GT: u32 = '>' as u32;
        const BANG: u32 = '!' as u32;
        const SLASH: u32 = '/' as u32;
        const QUESTION: u32 = '?' as u32;
        const EQUALS: u32 = '=' as u32;
        const QUOTE: u32 = '"' as u32;
        const APOSTROPHE: u32 = '\'' as u32;

        loop {
            if current_buffer_idx >= buffer_size {
                if self.stream.is_eof() {
                    return true;
                }

                let plane_size = self.xml_plane_size;
                let buffer_chars = self.stream.read_block(&mut buffer[..plane_size]);
                if buffer_chars == 0 {
                    return true;
                }

                current_buffer_idx = 0;
                buffer_size = buffer_chars;
            }

            while current_buffer_idx < buffer_size {
                let ch = buffer[current_buffer_idx];
                match current_parser_state {
                    XmlSyntaxState::Text => {
                        if ch == LT {
                            if !self.current_text.is_empty() {
                                let text = self.get_text_data();
                                let node = doc.create_text(&text);
                                self.append_to_current(doc, node);
                            } else {
                                current_buffer_idx += 1;
                                current_parser_state = XmlSyntaxState::Node;
                            }
                        } else {
                            // Fail if there is text outside of the root
                            // element, ignore whitespace/null.
                            if node_type_stack.is_empty()
                                && ch != 0
                                && !char::from_u32(ch).is_some_and(fxsys_iswspace)
                            {
                                return false;
                            }
                            self.process_text_char(ch);
                            current_buffer_idx += 1;
                        }
                    }
                    XmlSyntaxState::Node => {
                        if ch == BANG {
                            current_buffer_idx += 1;
                            current_parser_state = XmlSyntaxState::SkipCommentOrDecl;
                        } else if ch == SLASH {
                            current_buffer_idx += 1;
                            current_parser_state = XmlSyntaxState::CloseElement;
                        } else if ch == QUESTION {
                            node_type_stack.push(XmlNodeType::Instruction);
                            current_buffer_idx += 1;
                            current_parser_state = XmlSyntaxState::Target;
                        } else {
                            node_type_stack.push(XmlNodeType::Element);
                            current_parser_state = XmlSyntaxState::Tag;
                        }
                    }
                    XmlSyntaxState::Target => {
                        if !Self::is_xml_name_char(ch, self.current_text.is_empty()) {
                            if self.current_text.is_empty() {
                                return false;
                            }

                            current_parser_state = XmlSyntaxState::TargetData;

                            let target_name = self.get_text_data();
                            if target_name == "originalXFAVersion" || target_name == "acrobat" {
                                let node = doc.create_instruction(&target_name);
                                self.append_to_current(doc, node);
                                self.current_node = node.0;
                            }
                        } else {
                            self.current_text.push(ch);
                            current_buffer_idx += 1;
                        }
                    }
                    XmlSyntaxState::Tag => {
                        if !Self::is_xml_name_char(ch, self.current_text.is_empty()) {
                            if self.current_text.is_empty() {
                                return false;
                            }

                            current_parser_state = XmlSyntaxState::AttriName;

                            let name = self.get_text_data();
                            let child = doc.create_element(&name);
                            self.append_to_current(doc, child);
                            self.current_node = child.0;
                        } else {
                            self.current_text.push(ch);
                            current_buffer_idx += 1;
                        }
                    }
                    XmlSyntaxState::AttriName => {
                        if self.current_text.is_empty() && is_xml_white_space(ch) {
                            current_buffer_idx += 1;
                            continue;
                        }
                        if !Self::is_xml_name_char(ch, self.current_text.is_empty()) {
                            // PDFium takes the stack for not empty, which
                            // it is not in this state.
                            let Some(&top) = node_type_stack.last() else {
                                return false;
                            };
                            if self.current_text.is_empty() {
                                if top == XmlNodeType::Element {
                                    if ch == GT || ch == SLASH {
                                        current_parser_state = XmlSyntaxState::BreakElement;
                                        continue;
                                    }
                                } else if top == XmlNodeType::Instruction {
                                    if ch == QUESTION {
                                        current_parser_state = XmlSyntaxState::CloseInstruction;
                                        current_buffer_idx += 1;
                                    } else {
                                        current_parser_state = XmlSyntaxState::TargetData;
                                    }
                                    continue;
                                }
                                return false;
                            } else {
                                if top == XmlNodeType::Instruction
                                    && ch != EQUALS
                                    && !is_xml_white_space(ch)
                                {
                                    current_parser_state = XmlSyntaxState::TargetData;
                                    continue;
                                }
                                current_parser_state = XmlSyntaxState::AttriEqualSign;
                                current_attribute_name = self.get_text_data();
                            }
                        } else {
                            self.current_text.push(ch);
                            current_buffer_idx += 1;
                        }
                    }
                    XmlSyntaxState::AttriEqualSign => {
                        if is_xml_white_space(ch) {
                            current_buffer_idx += 1;
                            continue;
                        }
                        if ch != EQUALS {
                            if node_type_stack.last() == Some(&XmlNodeType::Instruction) {
                                current_parser_state = XmlSyntaxState::TargetData;
                                continue;
                            }
                            return false;
                        } else {
                            current_parser_state = XmlSyntaxState::AttriQuotation;
                            current_buffer_idx += 1;
                        }
                    }
                    XmlSyntaxState::AttriQuotation => {
                        if is_xml_white_space(ch) {
                            current_buffer_idx += 1;
                            continue;
                        }
                        if ch != QUOTE && ch != APOSTROPHE {
                            return false;
                        }

                        current_quote_character = ch;
                        current_parser_state = XmlSyntaxState::AttriValue;
                        current_buffer_idx += 1;
                    }
                    XmlSyntaxState::AttriValue => {
                        if ch == current_quote_character {
                            if self.entity_start.is_some() {
                                return false;
                            }

                            current_quote_character = 0;
                            current_buffer_idx += 1;
                            current_parser_state = XmlSyntaxState::AttriName;

                            // Nothing is set for a node that is not an
                            // element, but the text is taken.
                            let value = self.get_text_data();
                            doc.set_attribute(
                                XmlNodeId(self.current_node),
                                &current_attribute_name,
                                &value,
                            );

                            current_attribute_name.clear();
                        } else {
                            self.process_text_char(ch);
                            current_buffer_idx += 1;
                        }
                    }
                    XmlSyntaxState::CloseInstruction => {
                        if ch != GT {
                            self.current_text.push(ch);
                            current_parser_state = XmlSyntaxState::TargetData;
                        } else if !self.current_text.is_empty() {
                            self.process_target_data(doc);
                        } else {
                            current_buffer_idx += 1;
                            if node_type_stack.pop().is_none() {
                                return false;
                            }

                            current_parser_state = XmlSyntaxState::Text;

                            let current = &doc.nodes[self.current_node];
                            if matches!(current.data, NodeData::Instruction { .. }) {
                                let Some(parent) = current.parent else {
                                    return false;
                                };
                                self.current_node = parent;
                            }
                        }
                    }
                    XmlSyntaxState::BreakElement => {
                        if ch == GT {
                            current_parser_state = XmlSyntaxState::Text;
                        } else if ch == SLASH {
                            current_parser_state = XmlSyntaxState::CloseElement;
                        } else {
                            return false;
                        }
                        current_buffer_idx += 1;
                    }
                    XmlSyntaxState::CloseElement => {
                        if !Self::is_xml_name_char(ch, self.current_text.is_empty()) {
                            if ch == GT {
                                if node_type_stack.pop().is_none() {
                                    return false;
                                }

                                current_parser_state = XmlSyntaxState::Text;

                                let current = &doc.nodes[self.current_node];
                                let NodeData::Element { name, .. } = &current.data else {
                                    return false;
                                };

                                let element_name = wide_to_string(&self.current_text);
                                if !element_name.is_empty() && element_name != *name {
                                    return false;
                                }
                                // PDFium takes the parent for granted: the
                                // root is never closed.
                                let Some(parent) = current.parent else {
                                    return false;
                                };
                                self.get_text_data();

                                self.current_node = parent;
                            } else if !is_xml_white_space(ch) {
                                return false;
                            }
                        } else {
                            self.current_text.push(ch);
                        }
                        current_buffer_idx += 1;
                    }
                    XmlSyntaxState::SkipCommentOrDecl => {
                        let current_view = &buffer[current_buffer_idx..];
                        if starts_with_ascii(current_view, b"--") {
                            current_buffer_idx += 2;
                            current_parser_state = XmlSyntaxState::SkipComment;
                        } else if starts_with_ascii_no_case(current_view, b"[CDATA[") {
                            current_buffer_idx += 7;
                            current_parser_state = XmlSyntaxState::SkipCData;
                        } else {
                            current_parser_state = XmlSyntaxState::SkipDeclNode;
                            current_character_to_skip_to = GT;
                            character_to_skip_too_stack.push(GT);
                        }
                    }
                    XmlSyntaxState::SkipCData => {
                        let current_view = &buffer[current_buffer_idx..];
                        if starts_with_ascii(current_view, b"]]>") {
                            current_buffer_idx += 3;
                            current_parser_state = XmlSyntaxState::Text;
                            let text = self.get_text_data();
                            let node = doc.create_char_data(&text);
                            self.append_to_current(doc, node);
                        } else {
                            self.current_text.push(ch);
                            current_buffer_idx += 1;
                        }
                    }
                    XmlSyntaxState::SkipDeclNode => {
                        if current_character_to_skip_to == APOSTROPHE
                            || current_character_to_skip_to == QUOTE
                        {
                            current_buffer_idx += 1;
                            if ch != current_character_to_skip_to {
                                continue;
                            }

                            skipped_to(
                                &mut character_to_skip_too_stack,
                                &mut current_parser_state,
                                &mut current_character_to_skip_to,
                            );
                        } else {
                            let open = match char::from_u32(ch) {
                                Some('<') => Some(GT),
                                Some('[') => Some(']' as u32),
                                Some('(') => Some(')' as u32),
                                Some('\'') => Some(APOSTROPHE),
                                Some('"') => Some(QUOTE),
                                _ => None,
                            };
                            match open {
                                Some(close) => {
                                    current_character_to_skip_to = close;
                                    character_to_skip_too_stack.push(close);
                                }
                                None => {
                                    if ch == current_character_to_skip_to {
                                        skipped_to(
                                            &mut character_to_skip_too_stack,
                                            &mut current_parser_state,
                                            &mut current_character_to_skip_to,
                                        );
                                    }
                                }
                            }
                            current_buffer_idx += 1;
                        }
                    }
                    XmlSyntaxState::SkipComment => {
                        let current_view = &buffer[current_buffer_idx..];
                        if starts_with_ascii(current_view, b"-->") {
                            current_buffer_idx += 2;
                            current_parser_state = XmlSyntaxState::Text;
                        }
                        current_buffer_idx += 1;
                    }
                    XmlSyntaxState::TargetData => {
                        if is_xml_white_space(ch) {
                            if self.current_text.is_empty() {
                                current_buffer_idx += 1;
                                continue;
                            }
                            if current_quote_character == 0 {
                                current_buffer_idx += 1;
                                self.process_target_data(doc);
                                continue;
                            }
                        }
                        if ch == QUESTION {
                            current_parser_state = XmlSyntaxState::CloseInstruction;
                            current_buffer_idx += 1;
                        } else if ch == QUOTE {
                            if current_quote_character == 0 {
                                current_quote_character = ch;
                                current_buffer_idx += 1;
                            } else if ch == current_quote_character {
                                current_quote_character = 0;
                                current_buffer_idx += 1;
                                self.process_target_data(doc);
                            } else {
                                return false;
                            }
                        } else {
                            self.current_text.push(ch);
                            current_buffer_idx += 1;
                        }
                    }
                }
            }
        }
    }

    /// `CFX_XMLParser::ProcessTextChar`: a character of text or of the
    /// value of an attribute, with the entities.
    fn process_text_char(&mut self, character: u32) {
        self.current_text.push(character);

        const SEMICOLON: u32 = ';' as u32;
        const AMPERSAND: u32 = '&' as u32;
        match self.entity_start {
            Some(entity_start) if character == SEMICOLON => {
                // Copy the entity out into a string and remove from the
                // current text. When we copy the entity we don't want to copy
                // out the & or the ; so we start shifted by one and want to
                // copy 2 less characters in total.
                let end = self.current_text.len() - 1;
                let entity: Vec<u32> = self
                    .current_text
                    .get(entity_start + 1..end)
                    .unwrap_or_default()
                    .to_vec();

                self.current_text.truncate(entity_start);

                let len = entity.len();
                if len > 0 {
                    if entity[0] == '#' as u32 {
                        let mut ch: u32 = 0;
                        if len > 1 && entity[1] == 'x' as u32 {
                            for &digit in &entity[2..] {
                                let Some(value) =
                                    char::from_u32(digit).and_then(|c| c.to_digit(16))
                                else {
                                    break;
                                };
                                ch = (ch << 4).wrapping_add(value);
                            }
                        } else {
                            for &digit in &entity[1..] {
                                let Some(value) =
                                    char::from_u32(digit).and_then(|c| c.to_digit(10))
                                else {
                                    break;
                                };
                                ch = ch.wrapping_mul(10).wrapping_add(value);
                            }
                        }
                        if ch > MAX_CHAR_RANGE {
                            ch = ' ' as u32;
                        }

                        if ch != 0 {
                            self.current_text.push(ch);
                        }
                    } else {
                        let replacement = match wide_to_string(&entity).as_str() {
                            "amp" => Some('&'),
                            "lt" => Some('<'),
                            "gt" => Some('>'),
                            "apos" => Some('\''),
                            "quot" => Some('"'),
                            _ => None,
                        };
                        if let Some(replacement) = replacement {
                            self.current_text.push(replacement as u32);
                        }
                    }
                }
                self.entity_start = None;
            }
            None if character == AMPERSAND => {
                self.entity_start = Some(self.current_text.len() - 1);
            }
            _ => {}
        }
    }

    /// `CFX_XMLParser::ProcessTargetData`
    fn process_target_data(&mut self, doc: &mut XmlDocument) {
        let target_data = self.get_text_data();
        if target_data.is_empty() {
            return;
        }

        doc.append_data(XmlNodeId(self.current_node), &target_data);
    }

    /// `CFX_XMLParser::GetTextData`
    fn get_text_data(&mut self) -> String {
        let ret = wide_to_string(&self.current_text);
        self.current_text.clear();
        self.entity_start = None;
        ret
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fxcrt/xml/cfx_xmlparser_unittest.cpp,
    // cfx_xmldocument_unittest.cpp, cfx_xmlelement_unittest.cpp,
    // cfx_xmlinstruction_unittest.cpp, cfx_xmltext_unittest.cpp,
    // cfx_xmlchardata_unittest.cpp, cfx_xmlnode_unittest.cpp
    //
    // Not ported: the tests of `Clone` and `Save`, and of cfx_xmlnode those
    // of the editing that is left out.

    use super::*;
    use fxcrt::stream::ReadOnlySpanStream;

    fn parse_bytes(input: &[u8]) -> Option<XmlDocument> {
        let mut parser = XmlParser::new(Rc::new(ReadOnlySpanStream::new(Vec::from(input))));
        parser.parse()
    }

    /// As PDFium's tests do: their input is the array of a string
    /// literal, which ends with a NUL.
    fn parse(input: &str) -> Option<XmlDocument> {
        let mut bytes = input.as_bytes().to_vec();
        bytes.push(0);
        parse_bytes(&bytes)
    }

    /// The text of the element named "script" at the top.
    fn script_text(input: &str) -> String {
        let doc = parse(input).unwrap();
        let script = doc.get_root().get_first_child_named("script").unwrap();
        script.get_text_data()
    }

    #[test]
    fn cfx_xml_parser_test_attributes_must_be_quoted() {
        let input = "<script display=1>\n\
                     </script>";
        assert!(parse(input).is_none());
    }

    #[test]
    fn cfx_xml_parser_test_attributes() {
        let input = "<script contentType=\"application/x-javascript\" display=\"1\">\n\
                     </script>";

        let doc = parse(input).unwrap();

        let script = doc.get_root().get_first_child_named("script").unwrap();

        assert_eq!(
            script.get_attribute("contentType"),
            "application/x-javascript"
        );
        assert_eq!(script.get_attribute("display"), "1");
    }

    #[test]
    fn cfx_xml_parser_test_c_data() {
        let input = "<script>\n  <![CDATA[\n    if (a[1] < 3)\n      app.alert(\"Tclams\");\n  ]]>\n</script>";

        let cdata = "\n  \n    if (a[1] < 3)\n      app.alert(\"Tclams\");\n  \n";

        assert_eq!(script_text(input), cdata);
    }

    #[test]
    fn cfx_xml_parser_test_c_data_with_inner_script() {
        let input = "<script>\n  <![CDATA[\n    if (a[1] < 3)\n      app.alert(\"Tclams\");\n    </script>\n  ]]>\n</script>";

        let cdata = "\n  \n    if (a[1] < 3)\n      app.alert(\"Tclams\");\n    </script>\n  \n";

        assert_eq!(script_text(input), cdata);
    }

    #[test]
    fn cfx_xml_parser_test_arrow_bang_arrow() {
        let input = "<script>\n  <!>\n</script>";
        assert_eq!(script_text(input), "\n  \n");
    }

    #[test]
    fn cfx_xml_parser_test_arrow_bang_bracket_arrow() {
        let input = "<script>\n  <![>\n</script>";
        assert_eq!(script_text(input), "\n  ");
    }

    #[test]
    fn cfx_xml_parser_test_incomplete_c_data() {
        let input = "<script>\n  <![CDATA>\n</script>";
        assert_eq!(script_text(input), "\n  ");
    }

    #[test]
    fn cfx_xml_parser_test_un_closed_c_data() {
        let input = "<script>\n  <![CDATA[\n</script>";
        assert_eq!(script_text(input), "\n  ");
    }

    #[test]
    fn cfx_xml_parser_test_empty_c_data() {
        let input = "<script>\n  <![CDATA[]]>\n</script>";
        assert_eq!(script_text(input), "\n  \n");
    }

    #[test]
    fn cfx_xml_parser_test_comment() {
        let input = "<script>\n  <!-- A Comment -->\n</script>";
        assert_eq!(script_text(input), "\n  \n");
    }

    #[test]
    fn cfx_xml_parser_test_incorrect_comment_start() {
        let input = "<script>\n  <!- A Comment -->\n</script>";
        assert_eq!(script_text(input), "\n  \n");
    }

    #[test]
    fn cfx_xml_parser_test_comment_empty() {
        let input = "<script>\n  <!---->\n</script>";
        assert_eq!(script_text(input), "\n  \n");
    }

    #[test]
    fn cfx_xml_parser_test_comment_three_dash() {
        let input = "<script>\n  <!--->\n</script>";
        assert_eq!(script_text(input), "\n  ");
    }

    #[test]
    fn cfx_xml_parser_test_comment_two_dash() {
        let input = "<script>\n  <!-->\n</script>";
        assert_eq!(script_text(input), "\n  ");
    }

    #[test]
    fn cfx_xml_parser_test_entities() {
        let input = concat!(
            "<script>",
            "&#66;",                    // B
            "&#x54;",                   // T
            "&#x6a;",                   // j
            "&#x00000000000000000048;", // H
            "&#x0000000000000000AB48;", // \xab48
            "&#x0000000000000000000;",
            "&amp;",
            "&lt;",
            "&gt;",
            "&apos;",
            "&quot;",
            "&something_else;",
            "</script>"
        );

        assert_eq!(script_text(input), "BTjH\u{ab48}&<>'\"");
    }

    #[test]
    fn cfx_xml_parser_test_entity_overflow_hex() {
        let input = concat!(
            "<script>",
            "&#xaDBDFFFFF;",
            "&#xafffffffffffffffffffffffffffffffff;",
            "</script>"
        );

        assert_eq!(script_text(input), "  ");
    }

    #[test]
    fn cfx_xml_parser_test_entity_overflow_decimal() {
        let input = concat!(
            "<script>",
            "&#2914910205;",
            "&#29149102052342342134521341234512351234213452315;",
            "</script>"
        );

        assert_eq!(script_text(input), "  ");
    }

    #[test]
    fn cfx_xml_parser_test_is_xml_name_char() {
        assert!(!XmlParser::is_xml_name_char('-', true));
        assert!(XmlParser::is_xml_name_char('-', false));

        assert!(!XmlParser::is_xml_name_char('.', true));
        assert!(XmlParser::is_xml_name_char('.', false));

        assert!(!XmlParser::is_xml_name_char('0', true));
        assert!(XmlParser::is_xml_name_char('0', false));

        assert!(XmlParser::is_xml_name_char('a', true));
        assert!(XmlParser::is_xml_name_char('a', false));

        assert!(XmlParser::is_xml_name_char('A', true));
        assert!(XmlParser::is_xml_name_char('A', false));

        assert!(!XmlParser::is_xml_name_char('(', false));
        assert!(!XmlParser::is_xml_name_char('(', true));
        assert!(!XmlParser::is_xml_name_char(')', false));
        assert!(!XmlParser::is_xml_name_char(')', true));
        assert!(!XmlParser::is_xml_name_char('[', false));
        assert!(!XmlParser::is_xml_name_char('[', true));
        assert!(!XmlParser::is_xml_name_char(']', false));
        assert!(!XmlParser::is_xml_name_char(']', true));

        assert!(!XmlParser::is_xml_name_char(0x2069u32, true));
        assert!(XmlParser::is_xml_name_char(0x2070u32, true));
        assert!(XmlParser::is_xml_name_char(0x2073u32, true));
        assert!(XmlParser::is_xml_name_char(0x218Fu32, true));
        assert!(!XmlParser::is_xml_name_char(0x2190u32, true));

        assert!(!XmlParser::is_xml_name_char(0xFDEFu32, true));
        assert!(XmlParser::is_xml_name_char(0xFDF0u32, true));
        assert!(XmlParser::is_xml_name_char(0xFDF1u32, true));
        assert!(XmlParser::is_xml_name_char(0xFFFDu32, true));
        assert!(!XmlParser::is_xml_name_char(0xFFFEu32, true));
        // Beyond the table.
        assert!(!XmlParser::is_xml_name_char(0x1F600u32, false));
    }

    #[test]
    fn cfx_xml_parser_test_bad_element_close() {
        assert!(parse("</endtag>").is_none());
    }

    #[test]
    fn cfx_xml_parser_test_double_element_close() {
        assert!(parse("<p></p></p>").is_none());
    }

    #[test]
    fn cfx_xml_parser_test_parse_instruction() {
        let input = "<?originalXFAVersion http://www.xfa.org/schema/xfa-template/3.3/ ?>\
                     <form></form>";

        let doc = parse(input).unwrap();

        let root = doc.get_root();
        let first = root.node().get_first_child().unwrap();
        assert_eq!(first.get_type(), XmlNodeType::Instruction);

        let instruction = first.as_instruction().unwrap();
        assert!(instruction.is_original_xfa_version());
        assert_eq!(
            instruction.get_target_data(),
            ["http://www.xfa.org/schema/xfa-template/3.3/"]
        );
    }

    #[test]
    fn cfx_xml_parser_test_bad_entity() {
        let input = "<script>Test &<p>; thing</script>";
        assert!(parse(input).is_none());
    }

    #[test]
    fn cfx_xml_parser_test_empty_input() {
        let doc = parse("").unwrap();
        assert!(doc.get_root().node().get_first_child().is_none());
        // No byte at all is refused.
        assert!(parse_bytes(b"").is_none());
    }

    #[test]
    fn cfx_xml_parser_test_invalid_tag_names() {
        assert!(parse("<1tag></1tag>").is_none());
        assert!(parse("<tag></1tag>").is_none());
        assert!(parse("<foo></bar>").is_none());
    }

    #[test]
    fn cfx_xml_parser_test_instruction_with_question_marks() {
        let input = "<?acrobat some ? data ?><root></root>";
        let doc = parse(input).unwrap();
        let first = doc.get_root().node().get_first_child().unwrap();
        assert_eq!(first.get_type(), XmlNodeType::Instruction);
    }

    #[test]
    fn cfx_xml_document_test_root() {
        let doc = XmlDocument::new();
        assert_eq!(doc.get_root().get_name(), "root");
        assert!(doc.get_root().node().get_parent().is_none());
    }

    #[test]
    fn cfx_xml_document_test_create_node() {
        let mut doc = XmlDocument::new();
        let id = doc.create_element("elem");
        let node = doc.node(id).unwrap();

        assert_eq!(node.get_type(), XmlNodeType::Element);
        assert_eq!(node.as_element().unwrap().get_name(), "elem");
    }

    #[test]
    fn cfx_xml_element_test_get_type_and_name() {
        let mut doc = XmlDocument::new();
        let id = doc.create_element("node");
        let node = doc.node(id).unwrap();
        assert_eq!(node.get_type(), XmlNodeType::Element);
        assert_eq!(node.as_element().unwrap().get_name(), "node");
    }

    #[test]
    fn cfx_xml_element_test_get_local_tag_name_and_namespace_prefix() {
        let mut doc = XmlDocument::new();
        let node1 = doc.create_element("node1");
        let node2 = doc.create_element("test:node2");
        let node1 = doc.node(node1).unwrap().as_element().unwrap();
        let node2 = doc.node(node2).unwrap().as_element().unwrap();
        assert_eq!(node1.get_local_tag_name(), "node1");
        assert_eq!(node2.get_local_tag_name(), "node2");
        assert_eq!(node1.get_namespace_prefix(), "");
        assert_eq!(node2.get_namespace_prefix(), "test");
    }

    #[test]
    fn cfx_xml_element_test_get_namespace_uri() {
        let mut doc = XmlDocument::new();
        let node1 = doc.create_element("node1");
        let uri = |doc: &XmlDocument, id| {
            doc.node(id)
                .unwrap()
                .as_element()
                .unwrap()
                .get_namespace_uri()
        };
        assert_eq!(uri(&doc, node1), "");

        doc.set_attribute(node1, "xmlns", "https://example.org/ns1");
        assert_eq!(uri(&doc, node1), "https://example.org/ns1");

        let node2 = doc.create_element("test:node2");
        assert_eq!(uri(&doc, node2), "");

        doc.set_attribute(node2, "xmlns", "https://example.org/ns2");
        assert_eq!(uri(&doc, node2), "");

        doc.set_attribute(node2, "xmlns:test", "https://example.org/ns2");
        assert_eq!(uri(&doc, node2), "https://example.org/ns2");

        // The namespace of an ancestor.
        let child = doc.create_element("test:child");
        doc.append_last_child(node2, child);
        assert_eq!(uri(&doc, child), "https://example.org/ns2");
    }

    #[test]
    fn cfx_xml_element_test_attributes() {
        let mut doc = XmlDocument::new();
        let id = doc.create_element("test:node");
        doc.set_attribute(id, "first", "one");
        doc.set_attribute(id, "second", "two");

        let node = doc.node(id).unwrap().as_element().unwrap();
        assert!(node.has_attribute("first"));
        assert_eq!(node.get_attribute("first"), "one");
        assert!(node.has_attribute("second"));
        assert_eq!(node.get_attribute("second"), "two");

        assert_eq!(node.get_attributes().len(), 2);

        doc.remove_attribute(id, "first");
        let node = doc.node(id).unwrap().as_element().unwrap();
        assert!(!node.has_attribute("first"));
        assert_eq!(node.get_attribute("first"), "");

        assert_eq!(node.get_attributes().len(), 1);
    }

    #[test]
    fn cfx_xml_element_test_get_first_child_named() {
        let mut doc = XmlDocument::new();
        let node = doc.create_element("node");
        let node_child1 = doc.create_element("node-child");
        doc.append_last_child(node, node_child1);

        let element = doc.node(node).unwrap().as_element().unwrap();
        let found = element.get_first_child_named("node-child").unwrap();
        assert_eq!(found.node().id(), node_child1);
        // `GetFirstChildNamedMissing`
        assert!(element.get_first_child_named("node-sibling").is_none());
    }

    #[test]
    fn cfx_xml_element_test_get_nth_child_named() {
        let mut doc = XmlDocument::new();
        let node = doc.create_element("node");
        let node_child1 = doc.create_element("node-child");
        let node_child2 = doc.create_element("node-child");
        let node_child3 = doc.create_element("node-child");
        doc.append_last_child(node, node_child1);
        doc.append_last_child(node, node_child2);
        doc.append_last_child(node, node_child3);

        let element = doc.node(node).unwrap().as_element().unwrap();
        let found = element.get_nth_child_named("node-child", 2).unwrap();
        assert_eq!(found.node().id(), node_child3);
        // `GetNthChildNamedMissingChild`
        assert!(element.get_nth_child_named("node-child", 5).is_none());
    }

    #[test]
    fn cfx_xml_element_test_get_text_data() {
        let mut doc = XmlDocument::new();
        let node = doc.create_element("node");

        let text_child1 = doc.create_text("Text Child 1");
        doc.append_last_child(node, text_child1);

        let node_child1 = doc.create_element("Node child");
        doc.append_last_child(node, node_child1);

        let text_child2 = doc.create_text("Text Child 2");
        doc.append_last_child(node_child1, text_child2);

        let char_data1 = doc.create_char_data("Char Data");
        doc.append_last_child(node, char_data1);

        let element = doc.node(node).unwrap().as_element().unwrap();
        assert_eq!(element.get_text_data(), "Text Child 1Char Data");
    }

    #[test]
    fn cfx_xml_instruction_test_get_type_and_target_data() {
        let mut doc = XmlDocument::new();
        let acrobat = doc.create_instruction("acrobat");
        let xfa = doc.create_instruction("originalXFAVersion");
        doc.append_data(acrobat, "data1");
        doc.append_data(acrobat, "data2");

        let node = doc.node(acrobat).unwrap();
        assert_eq!(node.get_type(), XmlNodeType::Instruction);
        let instruction = node.as_instruction().unwrap();
        assert!(instruction.is_acrobat());
        assert!(!instruction.is_original_xfa_version());
        assert_eq!(instruction.get_target_data(), ["data1", "data2"]);

        let instruction = doc.node(xfa).unwrap().as_instruction().unwrap();
        assert!(!instruction.is_acrobat());
        assert!(instruction.is_original_xfa_version());
        assert!(instruction.get_target_data().is_empty());
        assert!(doc.node(xfa).unwrap().as_element().is_none());
    }

    #[test]
    fn cfx_xml_text_test_get_type_get_text_set_text() {
        let mut doc = XmlDocument::new();
        let text = doc.create_text("my text");
        let node = doc.node(text).unwrap();
        assert_eq!(node.get_type(), XmlNodeType::Text);
        assert_eq!(node.as_text().unwrap().get_text(), "my text");
        assert!(node.as_char_data().is_none());

        doc.set_text(text, "new text");
        assert_eq!(
            doc.node(text).unwrap().as_text().unwrap().get_text(),
            "new text"
        );
    }

    #[test]
    fn cfx_xml_char_data_test_get_type_get_text() {
        let mut doc = XmlDocument::new();
        let data = doc.create_char_data("My Data");
        let node = doc.node(data).unwrap();
        assert_eq!(node.get_type(), XmlNodeType::CharData);
        assert_eq!(node.as_text().unwrap().get_text(), "My Data");
        assert_eq!(node.as_char_data().unwrap().get_text(), "My Data");
    }

    #[test]
    fn cfx_xml_node_test_get_parent_get_root_get_children() {
        let mut doc = XmlDocument::new();
        let node1 = doc.create_element("node");
        let node2 = doc.create_element("node2");
        let node3 = doc.create_element("node3");
        let node4 = doc.create_element("node4");

        doc.append_last_child(node1, node2);
        doc.append_last_child(node2, node3);
        doc.append_last_child(node1, node4);

        let node = |id| doc.node(id).unwrap();
        let ids = |node: Option<XmlNode<'_>>| node.map(|node| node.id());

        // `GetParent`
        assert_eq!(ids(node(node1).get_parent()), None);
        assert_eq!(ids(node(node2).get_parent()), Some(node1));
        assert_eq!(ids(node(node3).get_parent()), Some(node2));

        // `GetRoot`
        assert_eq!(node(node1).get_root().id(), node1);
        assert_eq!(node(node2).get_root().id(), node1);
        assert_eq!(node(node3).get_root().id(), node1);

        // `GetChildren`
        assert_eq!(ids(node(node1).get_first_child()), Some(node2));
        assert_eq!(ids(node(node1).get_last_child()), Some(node4));
        assert_eq!(ids(node(node2).get_next_sibling()), Some(node4));
        assert_eq!(ids(node(node4).get_prev_sibling()), Some(node2));
        assert_eq!(ids(node(node4).get_next_sibling()), None);
        assert_eq!(ids(node(node2).get_first_child()), Some(node3));
        assert_eq!(ids(node(node3).get_first_child()), None);
    }

    #[test]
    fn append_last_child_takes_a_child_from_its_parent() {
        let mut doc = XmlDocument::new();
        let a = doc.create_element("a");
        let b = doc.create_element("b");
        let x = doc.create_element("x");
        let y = doc.create_element("y");
        let z = doc.create_element("z");
        for child in [x, y, z] {
            doc.append_last_child(a, child);
        }
        doc.append_last_child(b, y);

        let names = |doc: &XmlDocument, parent| {
            let mut names = Vec::new();
            let mut child = doc.node(parent).unwrap().get_first_child();
            while let Some(node) = child {
                names.push(node.as_element().unwrap().get_name().to_owned());
                child = node.get_next_sibling();
            }
            names
        };
        assert_eq!(names(&doc, a), ["x", "z"]);
        assert_eq!(names(&doc, b), ["y"]);
        assert_eq!(
            doc.node(z)
                .unwrap()
                .get_prev_sibling()
                .map(|node| node.id()),
            Some(x)
        );

        // A node is not made a child of itself or of its descendant.
        doc.append_last_child(a, a);
        doc.append_last_child(x, a);
        assert_eq!(names(&doc, a), ["x", "z"]);
        assert!(doc.node(a).unwrap().get_parent().is_none());
        // Nor is a name of another document used.
        doc.append_last_child(a, XmlNodeId(1000));
        assert!(doc.node(XmlNodeId(1000)).is_none());
    }

    #[test]
    fn nested_elements_text_and_self_closing() {
        let doc = parse("<a x='1'>one<b/>two<c y=\"&lt;2&gt;\">three</c></a>").unwrap();
        let a = doc.get_root().get_first_child_named("a").unwrap();
        assert_eq!(a.get_attribute("x"), "1");
        assert_eq!(a.get_text_data(), "onetwo");
        assert!(
            a.get_first_child_named("b")
                .unwrap()
                .node()
                .get_first_child()
                .is_none()
        );
        let c = a.get_first_child_named("c").unwrap();
        assert_eq!(c.get_attribute("y"), "<2>");
        assert_eq!(c.get_text_data(), "three");
        assert_eq!(c.node().get_parent(), Some(a.node()));
    }

    #[test]
    fn text_outside_of_the_root_element() {
        assert!(parse("text<a></a>").is_none());
        assert!(parse("<a></a>text").is_none());
        assert!(parse(" \n<a></a>\n ").is_some());
    }

    #[test]
    fn declarations_are_skipped() {
        let doc = parse("<?xml version=\"1.0\"?><!DOCTYPE a [<!ENTITY e \"<x>\"> ('>')]><a>t</a>")
            .unwrap();
        let root = doc.get_root();
        // The instruction is not kept, only the two that PDFium knows.
        let first = root.node().get_first_child().unwrap();
        assert_eq!(first.as_element().unwrap().get_name(), "a");
        assert_eq!(first.as_element().unwrap().get_text_data(), "t");
    }

    #[test]
    fn byte_order_marks() {
        let doc = parse_bytes(b"\xEF\xBB\xBF<a>\xC3\xA4</a>").unwrap();
        let a = doc.get_root().get_first_child_named("a").unwrap();
        assert_eq!(a.get_text_data(), "ä");

        let text = "<a>ä€🎨</a>";
        let mut le = vec![0xFF, 0xFE];
        let mut be = vec![0xFE, 0xFF];
        for unit in text.encode_utf16() {
            le.extend_from_slice(&unit.to_le_bytes());
            be.extend_from_slice(&unit.to_be_bytes());
        }
        for bytes in [le, be] {
            let doc = parse_bytes(&bytes).unwrap();
            let a = doc.get_root().get_first_child_named("a").unwrap();
            assert_eq!(a.get_text_data(), "ä€🎨");
        }

        // Without a mark: UTF-8, with what is not UTF-8 left out.
        let doc = parse_bytes(b"<a>\xC3\xA4\xFF\x80b</a>").unwrap();
        let a = doc.get_root().get_first_child_named("a").unwrap();
        assert_eq!(a.get_text_data(), "äb");
    }

    #[test]
    fn longer_than_a_block() {
        // The parser reads blocks of 1024 characters.
        let mut input = String::from("<a>");
        for i in 0..500 {
            input += &format!("<b n=\"{i}\">text {i}</b>");
        }
        input += "</a>";
        assert!(input.len() > 4096);
        let doc = parse(&input).unwrap();
        let a = doc.get_root().get_first_child_named("a").unwrap();
        let last = a.get_nth_child_named("b", 499).unwrap();
        assert_eq!(last.get_attribute("n"), "499");
        assert_eq!(last.get_text_data(), "text 499");
        assert!(a.get_nth_child_named("b", 500).is_none());

        // A UTF-8 sequence across the end of a block is lost, as in PDFium.
        let mut input = String::from("<a>");
        while input.len() < 1023 {
            input.push('x');
        }
        input += "äb</a>";
        let doc = parse(&input).unwrap();
        let a = doc.get_root().get_first_child_named("a").unwrap();
        assert_eq!(a.get_text_data(), "x".repeat(1020) + "b");
    }

    #[test]
    fn damaged_input_does_not_panic() {
        let mut long = String::from("<?xml version=\"1.0\"?><!DOCTYPE a [<!ENTITY e 'x'>]><a>");
        for i in 0..60 {
            long += &format!("<b n=\"{i}\" m='&amp;&#x41;'>t&lt;{i}<![CDATA[c]]><!-- c --></b>");
        }
        long += "<?acrobat a \"b c\" ?></a>";
        let mut utf16 = vec![0xFF, 0xFE];
        for unit in "<a x=\"1\">ä&#65;<b/></a>".encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        let samples: [&[u8]; 4] = [
            b"<script contentType=\"application/x-javascript\" display='1'>\n<![CDATA[a]]><!-- c --></script>",
            b"\xEF\xBB\xBF<?originalXFAVersion http://x/ ?><a><b>&#66;&amp;</b><!DOCTYPE x [ ( ' ) ]></a>",
            long.as_bytes(),
            &utf16,
        ];
        const MARKS: &[u8] = b"<>&;\"'?!/-[]=";

        // xorshift64
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as usize
        };
        for sample in samples {
            for _ in 0..3000 {
                let mut bytes = sample.to_vec();
                for _ in 0..1 + next() % 4 {
                    if bytes.is_empty() {
                        break;
                    }
                    let pos = next() % bytes.len();
                    match next() % 4 {
                        0 => bytes[pos] = next() as u8,
                        1 => {
                            bytes.remove(pos);
                        }
                        2 => bytes.truncate(pos),
                        _ => bytes.insert(pos, MARKS[next() % MARKS.len()]),
                    }
                }
                if let Some(doc) = parse_bytes(&bytes) {
                    // The tree holds together.
                    let mut child = doc.get_root().node().get_first_child();
                    while let Some(node) = child {
                        assert_eq!(node.get_parent(), Some(doc.get_root().node()));
                        child = node.get_next_sibling();
                    }
                }
            }
        }
    }

    #[test]
    fn deep_nesting_does_not_overflow() {
        let depth = 100_000;
        let input = "<a>".repeat(depth) + &"</a>".repeat(depth);
        let doc = parse(&input).unwrap();
        let mut node = doc.get_root().node();
        let mut count = 0;
        while let Some(child) = node.get_first_child() {
            node = child;
            count += 1;
        }
        assert_eq!(count, depth);
        assert_eq!(node.get_root(), doc.get_root().node());
    }
}
