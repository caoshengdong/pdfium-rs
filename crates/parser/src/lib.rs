// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! PDFium's parser (core/fpdfapi/parser): objects, syntax, cross references, encryption, filters.
//!
//! # The object model
//!
//! A PDF object is an [`Object`]: an enum with one variant for each of
//! PDFium's nine `CPDF_Object` subclasses, each holding an `Rc` of the
//! concrete type ([`Dictionary`], [`Array`], [`Stream`], ...). Cloning an
//! `Object`, or an `Rc<Dictionary>`, is what copying a `RetainPtr` is in
//! PDFium: another handle to the same object. PDFium mutates objects behind
//! shared pointers (the page tree is repaired in memory, strings are
//! decrypted in place), so the objects keep their contents in `Cell` and
//! `RefCell` and all their methods take `&self`.
//!
//! Indirect objects are owned by an [`IndirectObjectHolder`], which a
//! [`Document`] has. A [`Reference`] knows its holder weakly and is resolved
//! when it is followed: [`Object::get_direct`] and the typed getters of
//! [`Dictionary`] and [`Array`] ask the holder, which parses the object the
//! first time and keeps it. PDFium's guards against cycles are kept: the
//! holder does not parse an object while it is being parsed, the parser
//! keeps a set of the object numbers it is working on, and the syntax parser
//! stops at a nesting depth of 64.
//!
//! # Opening a document
//!
//! ```no_run
//! use std::rc::Rc;
//! use fpdf_parser::Document;
//! use fxcrt::stream::FileAccessStream;
//!
//! let file = Rc::new(FileAccessStream::create_from_filename("a.pdf").unwrap());
//! let doc = Document::new(None, None);
//! match doc.load_doc(file, &"".into()) {
//!     Ok(()) => println!("{} pages", doc.get_page_count()),
//!     Err(error) => println!("cannot open: {error:?}"),
//! }
//! ```
//!
//! # Names
//!
//! Types and methods are named after PDFium's (`CPDF_Dictionary::GetDictFor`
//! is [`Dictionary::get_dict_for`]). Three names differ because Rust has a
//! use for the plain one: `CPDF_Object::Clone` is `deep_clone` (`clone`
//! copies the handle), `CPDF_String` is [`string::String`] and is exported
//! from the crate root as [`PdfString`], and `CPDF_Parser::Error` is the
//! `Err` side of a `Result`, [`ParseError`].
//!
//! # Left out
//!
//! Writing (`WriteTo`, `CPDF_Encryptor`, `CPDF_FlateEncoder`, the creation
//! half of the security handler and `EncryptContent`), editing (the
//! methods of `CPDF_Document` that make, insert, move and delete pages;
//! `object_tree_traversal_util` and `tree_traversal_util`, which only the
//! editing and saving code uses), progressive loading (`CPDF_DataAvail`,
//! `CPDF_HintTables`, the availability checkers; [`ReadValidator`] passes
//! reads through), `CPDF_SeekableMultiStream` (XFA only), `CFDF_Document`,
//! the observers of an object's destruction, and the string pool that only
//! saves memory.

pub mod array;
pub mod cross_ref_table;
pub mod crypto_handler;
pub mod decode;
pub mod dictionary;
pub mod document;
pub mod indirect_object_holder;
pub mod linearized_header;
pub mod object;
pub mod object_stream;
pub mod object_walker;
pub mod parser;
pub mod read_validator;
pub mod reference;
pub mod security_handler;
pub mod simple_parser;
pub mod stream;
pub mod stream_acc;
pub mod string;
pub mod syntax_parser;
pub mod utility;

#[cfg(test)]
mod test_support;

pub use array::{Array, ArrayLocker};
pub use cross_ref_table::CrossRefTable;
pub use crypto_handler::{Cipher, CryptoHandler};
pub use dictionary::{Dictionary, DictionaryLocker};
pub use document::{
    Document, Extension, LinkListIface, PageDataIface, RenderDataIface, get_page_attr,
};
pub use indirect_object_holder::IndirectObjectHolder;
pub use linearized_header::LinearizedHeader;
pub use object::{
    Boolean, INVALID_OBJ_NUM, Name, Null, Number, Object, ObjectType, to_array, to_boolean,
    to_dictionary, to_name, to_number, to_reference, to_stream, to_string,
};
pub use object_stream::ObjectStream;
pub use object_walker::ObjectWalker;
pub use parser::{MAX_OBJECT_NUMBER, ParseError, ParsedObjectsHolder, Parser};
pub use read_validator::ReadValidator;
pub use reference::Reference;
pub use security_handler::SecurityHandler;
pub use simple_parser::SimpleParser;
pub use stream::Stream;
pub use stream_acc::StreamAcc;
pub use string::String as PdfString;
pub use syntax_parser::SyntaxParser;
