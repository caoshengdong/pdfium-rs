// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_parser.cpp, cpdf_parser.h

//! Reading the structure of a file: its version, its cross reference tables
//! and streams, its trailer, and the objects they point to.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::{Rc, Weak};

use fxcrt::ByteString;
use fxcrt::extension::{fxsys_decimal_char_to_int, fxsys_is_decimal_digit};
use fxcrt::safe_types::FileSize;
use fxcrt::stream::SeekableReadStream;
use fxcrt::string::string_to_int;
use fxcrt::system::{fxsys_atoi64, fxsys_atoui};

use crate::array::Array;
use crate::cross_ref_table::{CrossRefTable, ObjectInfo, ObjectType};
use crate::dictionary::Dictionary;
use crate::indirect_object_holder::IndirectObjectHolder;
use crate::linearized_header::LinearizedHeader;
use crate::object::{INVALID_OBJ_NUM, Object, to_dictionary, to_reference, to_stream};
use crate::object_stream::ObjectStream;
use crate::read_validator::ReadValidator;
use crate::security_handler::SecurityHandler;
use crate::stream::FILE_BUF_SIZE;
use crate::stream_acc::StreamAcc;
use crate::syntax_parser::{ParseType, SyntaxParser};
use crate::utility::get_header_offset;

/// `CPDF_Parser::kMaxObjectNumber`: a limit on the maximum object number in
/// the xref table, so objects need to be in the range
/// [0, `MAX_OBJECT_NUMBER`].
///
/// Theoretical limits are higher, but this may be large enough in practice.
///
/// Note: This was 1M, but <https://crbug.com/910009> encountered a PDF with
/// object numbers in the 1.7M range. The PDF only has 10K objects, but they
/// are non-consecutive.
pub const MAX_OBJECT_NUMBER: u32 = 24 * 1024 * 1024;

/// `kMaxXRefSize`: a limit on the size of the xref table. Theoretical limits
/// are higher, but this may be large enough in practice. The max size should
/// always be 1 more than the max object number. Thus the valid range is
/// [1, `MAX_XREF_SIZE`].
const MAX_XREF_SIZE: i32 = MAX_OBJECT_NUMBER as i32 + 1;

/// `kPDFHeaderSize`: "%PDF-1.7\n"
const PDF_HEADER_SIZE: FileSize = 9;

/// `kMinFieldCount`: the required number of fields in a /W array in a
/// cross-reference stream dictionary.
const MIN_FIELD_COUNT: usize = 3;

/// `kNoTrailerObjectNumber`: trailers are inline.
const NO_TRAILER_OBJECT_NUMBER: u32 = 0;

/// `CPDF_Parser::Error` without `SUCCESS`, which is `Ok(())`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParseError {
    /// `FILE_ERROR`: the file could not be read.
    File,
    /// `FORMAT_ERROR`: the file is not a PDF file, or is too damaged.
    Format,
    /// `PASSWORD_ERROR`: the file is encrypted and the password is wrong.
    Password,
    /// `HANDLER_ERROR`: the file is encrypted with a security handler other
    /// than the standard one.
    Handler,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ParseError::File => "the file cannot be read",
            ParseError::Format => "the file is not a PDF file or is damaged",
            ParseError::Password => "the password is wrong",
            ParseError::Handler => "the security handler is not supported",
        })
    }
}

impl std::error::Error for ParseError {}

/// `CPDF_Parser::ParsedObjectsHolder`: what the parser asks of the owner of
/// the objects, which is the document. (That it is a
/// `CPDF_IndirectObjectHolder` is given to the parser separately, as an
/// [`IndirectObjectHolder`].)
pub trait ParsedObjectsHolder {
    /// `TryInit`: called when the cross references are loaded; false if the
    /// document cannot be used with them.
    fn try_init(&self) -> bool;
}

/// `CrossRefStreamIndexEntry`
struct CrossRefStreamIndexEntry {
    start_obj_num: u32,
    obj_count: u32,
}

/// `GetObjectTypeFromCrossRefStreamType`
fn get_object_type_from_cross_ref_stream_type(cross_ref_stream_type: u32) -> Option<ObjectType> {
    match cross_ref_stream_type {
        0 => Some(ObjectType::Free),
        1 => Some(ObjectType::Normal),
        2 => Some(ObjectType::Compressed),
        _ => None,
    }
}

/// `GetVarInt`. Use the `get_*_xref_stream_entry` functions below, instead
/// of calling this directly.
fn get_var_int(input: &[u8]) -> u32 {
    let mut result: u32 = 0;
    for &c in input {
        result = result.wrapping_mul(256).wrapping_add(u32::from(c));
    }
    result
}

// The following 3 functions retrieve variable length entries from
// cross-reference streams, as described in ISO 32000-1:2008 table 18. There
// are only 3 fields for any given entry. The caller made sure that the entry
// is as long as the fields together.

/// `GetFirstXRefStreamEntry`
fn get_first_xref_stream_entry(entry_span: &[u8], field_widths: &[u32]) -> u32 {
    let w0 = field_widths[0] as usize;
    get_var_int(entry_span.get(..w0).unwrap_or(&[]))
}

/// `GetSecondXRefStreamEntry`
fn get_second_xref_stream_entry(entry_span: &[u8], field_widths: &[u32]) -> u32 {
    let w0 = field_widths[0] as usize;
    let w1 = field_widths[1] as usize;
    get_var_int(entry_span.get(w0..w0 + w1).unwrap_or(&[]))
}

/// `GetThirdXRefStreamEntry`
fn get_third_xref_stream_entry(entry_span: &[u8], field_widths: &[u32]) -> u32 {
    let start = field_widths[0] as usize + field_widths[1] as usize;
    let w2 = field_widths[2] as usize;
    get_var_int(entry_span.get(start..start + w2).unwrap_or(&[]))
}

/// `GetCrossRefStreamIndices`
fn get_cross_ref_stream_indices(array: Option<&Array>, size: u32) -> Vec<CrossRefStreamIndexEntry> {
    let mut indices = Vec::new();
    if let Some(array) = array {
        for i in 0..array.size() / 2 {
            let Some(start_num_obj) = array.get_number_at(i * 2) else {
                continue;
            };
            let Ok(start_num) = u32::try_from(start_num_obj.get_integer()) else {
                continue;
            };
            let Some(count_obj) = array.get_number_at(i * 2 + 1) else {
                continue;
            };
            let Ok(count) = u32::try_from(count_obj.get_integer()) else {
                continue;
            };
            if count == 0 {
                continue;
            }
            indices.push(CrossRefStreamIndexEntry {
                start_obj_num: start_num,
                obj_count: count,
            });
        }
    }

    if indices.is_empty() {
        indices.push(CrossRefStreamIndexEntry {
            start_obj_num: 0,
            obj_count: size,
        });
    }
    indices
}

/// `GetFieldWidths`
fn get_field_widths(array: Option<&Array>) -> Vec<u32> {
    let Some(array) = array else {
        return Vec::new();
    };
    array
        .objects()
        .iter()
        .map(|obj| obj.get_integer() as u32)
        .collect()
}

/// `CPDF_Parser::CrossRefObjData`
#[derive(Clone, Copy, Default)]
struct CrossRefObjData {
    obj_num: u32,
    info: ObjectInfo,
}

/// `ScopedSetInsertion<uint32_t>`: a number that is in a set for as long as
/// this lives.
struct ScopedSetInsertion<'a> {
    set: &'a RefCell<BTreeSet<u32>>,
    value: u32,
}

impl<'a> ScopedSetInsertion<'a> {
    fn new(set: &'a RefCell<BTreeSet<u32>>, value: u32) -> Self {
        set.borrow_mut().insert(value);
        ScopedSetInsertion { set, value }
    }
}

impl Drop for ScopedSetInsertion<'_> {
    fn drop(&mut self) {
        self.set.borrow_mut().remove(&self.value);
    }
}

/// `CPDF_Parser`: reads the structure of a file and parses its objects when
/// they are asked for.
///
/// A [`Document`](crate::Document) makes its own parser; one is made
/// directly only to look at a file's structure.
pub struct Parser {
    syntax: RefCell<Option<Rc<SyntaxParser>>>,
    objects_holder: Rc<IndirectObjectHolder>,
    parsed_objects_holder: Option<Weak<dyn ParsedObjectsHolder>>,

    has_parsed: Cell<bool>,
    xref_stream: Cell<bool>,
    xref_table_rebuilt: Cell<bool>,
    file_version: Cell<i32>,
    metadata_objnum: Cell<u32>,
    // `cross_ref_table` must not be `None`.
    cross_ref_table: RefCell<Option<Box<CrossRefTable>>>,
    last_xref_offset: Cell<FileSize>,
    security_handler: RefCell<Option<Rc<SecurityHandler>>>,
    password: RefCell<ByteString>,
    linearized: RefCell<Option<Rc<LinearizedHeader>>>,

    // Map of object streams, keyed by the object number of the stream.
    object_stream_map: RefCell<BTreeMap<u32, Option<Rc<ObjectStream>>>>,

    // All indirect object numbers that are being parsed.
    parsing_obj_nums: RefCell<BTreeSet<u32>>,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    /// `CPDF_Parser()`: a parser with objects of its own. As in PDFium, its
    /// holder parses nothing by itself: see
    /// [`IndirectObjectHolder::set_parse_indirect_object`].
    pub fn new() -> Self {
        Self::make(IndirectObjectHolder::new(), None)
    }

    /// `CPDF_Parser(ParsedObjectsHolder* holder)`: a parser for a document,
    /// which gives its object holder and itself.
    pub fn with_holder(
        objects_holder: Rc<IndirectObjectHolder>,
        parsed_objects_holder: Weak<dyn ParsedObjectsHolder>,
    ) -> Self {
        Self::make(objects_holder, Some(parsed_objects_holder))
    }

    fn make(
        objects_holder: Rc<IndirectObjectHolder>,
        parsed_objects_holder: Option<Weak<dyn ParsedObjectsHolder>>,
    ) -> Self {
        Parser {
            syntax: RefCell::new(None),
            objects_holder,
            parsed_objects_holder,
            has_parsed: Cell::new(false),
            xref_stream: Cell::new(false),
            xref_table_rebuilt: Cell::new(false),
            file_version: Cell::new(0),
            metadata_objnum: Cell::new(0),
            cross_ref_table: RefCell::new(Some(Box::new(CrossRefTable::new()))),
            last_xref_offset: Cell::new(0),
            security_handler: RefCell::new(None),
            password: RefCell::new(ByteString::new()),
            linearized: RefCell::new(None),
            object_stream_map: RefCell::new(BTreeMap::new()),
            parsing_obj_nums: RefCell::new(BTreeSet::new()),
        }
    }

    /// The holder of the objects that this parser parses.
    pub fn objects_holder(&self) -> &Rc<IndirectObjectHolder> {
        &self.objects_holder
    }

    /// `objects_holder_->TryInit()`. `ObjectsHolderStub::TryInit` is true.
    fn try_init(&self) -> bool {
        match &self.parsed_objects_holder {
            None => true,
            Some(holder) => holder.upgrade().is_some_and(|holder| holder.try_init()),
        }
    }

    fn syntax(&self) -> Option<Rc<SyntaxParser>> {
        self.syntax.borrow().clone()
    }

    /// Reads the cross reference table, which is never absent.
    fn with_table<R>(&self, f: impl FnOnce(&CrossRefTable) -> R) -> R {
        match self.cross_ref_table.borrow().as_deref() {
            Some(table) => f(table),
            None => f(&CrossRefTable::new()),
        }
    }

    /// Changes the cross reference table.
    fn with_table_mut<R>(&self, f: impl FnOnce(&mut CrossRefTable) -> R) -> R {
        let mut table = self.cross_ref_table.borrow_mut();
        f(table.get_or_insert_with(|| Box::new(CrossRefTable::new())))
    }

    /// `cross_ref_table_ = CPDF_CrossRefTable::MergeUp(current, top)` where
    /// one of the two is the parser's table.
    fn merge_table(&self, new_table: CrossRefTable, new_is_top: bool) {
        let mut slot = self.cross_ref_table.borrow_mut();
        let old = slot.take();
        let new_table = Some(Box::new(new_table));
        *slot = if new_is_top {
            CrossRefTable::merge_up(old, new_table)
        } else {
            CrossRefTable::merge_up(new_table, old)
        };
    }

    /// `CPDF_Parser::GetLastObjNum`
    pub fn get_last_obj_num(&self) -> u32 {
        self.with_table(|table| {
            table
                .objects_info()
                .keys()
                .next_back()
                .copied()
                .unwrap_or(0)
        })
    }

    /// `CPDF_Parser::IsValidObjectNumber`
    pub fn is_valid_object_number(&self, objnum: u32) -> bool {
        objnum <= self.get_last_obj_num()
    }

    /// `CPDF_Parser::GetObjectPositionOrZero`
    pub fn get_object_position_or_zero(&self, objnum: u32) -> FileSize {
        self.with_table(|table| match table.get_object_info(objnum) {
            Some(info) if info.type_ == ObjectType::Normal => info.pos,
            _ => 0,
        })
    }

    /// `CPDF_Parser::IsObjectFree`
    pub fn is_object_free(&self, objnum: u32) -> bool {
        self.with_table(|table| {
            table
                .get_object_info(objnum)
                .is_none_or(|info| info.type_ == ObjectType::Free)
        })
    }

    /// `CPDF_Parser::InitSyntaxParser`
    fn init_syntax_parser(&self, validator: Rc<ReadValidator>) -> bool {
        let Some(header_offset) = get_header_offset(&*validator) else {
            return false;
        };
        if validator.get_size() < header_offset + PDF_HEADER_SIZE {
            return false;
        }
        *self.syntax.borrow_mut() = Some(Rc::new(SyntaxParser::with_validator(
            validator,
            header_offset,
        )));
        self.parse_file_version()
    }

    /// `CPDF_Parser::ParseFileVersion`
    fn parse_file_version(&self) -> bool {
        self.file_version.set(0);
        let Some(syntax) = self.syntax() else {
            return false;
        };
        let Some(ch) = syntax.get_char_at(5) else {
            return false;
        };
        if fxsys_is_decimal_digit(ch) {
            self.file_version.set(fxsys_decimal_char_to_int(ch) * 10);
        }

        let Some(ch) = syntax.get_char_at(7) else {
            return false;
        };
        if fxsys_is_decimal_digit(ch) {
            self.file_version
                .set(self.file_version.get() + fxsys_decimal_char_to_int(ch));
        }
        true
    }

    /// `CPDF_Parser::StartParse`: reads the structure of the file.
    pub fn start_parse(
        &self,
        file_access: Rc<dyn SeekableReadStream>,
        password: &ByteString,
    ) -> Result<(), ParseError> {
        if !self.init_syntax_parser(ReadValidator::new(file_access)) {
            return Err(ParseError::Format);
        }
        self.set_password(password);
        self.start_parse_internal()
    }

    /// `CPDF_Parser::StartParseInternal`
    pub(crate) fn start_parse_internal(&self) -> Result<(), ParseError> {
        debug_assert!(!self.has_parsed.get());
        debug_assert!(!self.xref_table_rebuilt.get());
        self.has_parsed.set(true);
        self.xref_stream.set(false);

        self.last_xref_offset.set(self.parse_start_xref());
        if self.last_xref_offset.get() >= PDF_HEADER_SIZE {
            if !self.load_all_cross_ref_tables_and_streams(self.last_xref_offset.get()) {
                if !self.rebuild_cross_ref() {
                    return Err(ParseError::Format);
                }

                self.xref_table_rebuilt.set(true);
                self.last_xref_offset.set(0);
            }
        } else {
            if !self.rebuild_cross_ref() {
                return Err(ParseError::Format);
            }

            self.xref_table_rebuilt.set(true);
        }
        self.set_encrypt_handler()?;

        if self.get_root().is_none() || !self.try_init() {
            if self.xref_table_rebuilt.get() {
                return Err(ParseError::Format);
            }

            self.release_encrypt_handler();
            if !self.rebuild_cross_ref() {
                return Err(ParseError::Format);
            }

            self.set_encrypt_handler()?;

            self.try_init();
            if self.get_root().is_none() {
                return Err(ParseError::Format);
            }
        }
        self.finish_start_parse(false)
    }

    /// The end that `StartParseInternal` and `StartLinearizedParse` have in
    /// common. Of the two only `StartLinearizedParse` reads the metadata's
    /// object number when the metadata *is* encrypted (PDFium has it so;
    /// what is meant is the other way round, as in `StartParseInternal`).
    fn finish_start_parse(&self, linearized: bool) -> Result<(), ParseError> {
        if self.get_root_obj_num() == INVALID_OBJ_NUM {
            self.release_encrypt_handler();
            if !self.rebuild_cross_ref() || self.get_root_obj_num() == INVALID_OBJ_NUM {
                return Err(ParseError::Format);
            }

            self.set_encrypt_handler()?;
        }
        let security_handler = self.get_security_handler();
        if let Some(security_handler) = security_handler
            && security_handler.is_metadata_encrypted() == linearized
        {
            let metadata = self
                .get_root()
                .and_then(|root| to_reference(root.get_object_for("Metadata")));
            if let Some(metadata) = metadata {
                self.metadata_objnum.set(metadata.get_ref_obj_num());
            }
        }
        Ok(())
    }

    /// `CPDF_Parser::ParseStartXRef`: the offset that follows the last
    /// "startxref" of the file, or 0.
    pub(crate) fn parse_start_xref(&self) -> FileSize {
        const START_XREF_KEYWORD: &[u8] = b"startxref";
        let Some(syntax) = self.syntax() else {
            return 0;
        };
        syntax.set_pos(syntax.get_document_size() - START_XREF_KEYWORD.len() as FileSize);
        if !syntax.backwards_search_to_word(START_XREF_KEYWORD, 4096) {
            return 0;
        }

        // Skip "startxref" keyword.
        syntax.get_keyword();

        // Read XRef offset.
        let xref_offset_result = syntax.get_next_word();
        if !xref_offset_result.is_number || xref_offset_result.word.is_empty() {
            return 0;
        }

        let result = fxsys_atoi64(xref_offset_result.word.as_bytes());
        if result >= syntax.get_document_size() {
            return 0;
        }
        result
    }

    /// `CPDF_Parser::SetEncryptHandler`
    fn set_encrypt_handler(&self) -> Result<(), ParseError> {
        self.release_encrypt_handler();
        if self.get_trailer().is_none() {
            return Err(ParseError::Format);
        }

        let Some(encrypt_dict) = self.get_encrypt_dict() else {
            return Ok(());
        };

        if encrypt_dict.get_name_for("Filter") != "Standard" {
            return Err(ParseError::Handler);
        }

        let mut security_handler = SecurityHandler::new();
        if !security_handler.on_init(&encrypt_dict, self.get_id_array(), &self.get_password()) {
            return Err(ParseError::Password);
        }

        *self.security_handler.borrow_mut() = Some(Rc::new(security_handler));
        Ok(())
    }

    /// `CPDF_Parser::ReleaseEncryptHandler`
    fn release_encrypt_handler(&self) {
        *self.security_handler.borrow_mut() = None;
    }

    /// `CPDF_Parser::VerifyCrossRefTable`.
    ///
    /// Ideally, all the cross reference entries should be verified.
    /// In reality, we rarely see well-formed cross references don't match
    /// with the objects. crbug/602650 showed a case where object numbers
    /// in the cross reference table are all off by one.
    fn verify_cross_ref_table(&self) -> bool {
        let Some(syntax) = self.syntax() else {
            return false;
        };
        // Find the first non-zero position.
        let first = self.with_table(|table| {
            table
                .objects_info()
                .iter()
                .find(|(_, info)| info.pos > 0)
                .map(|(objnum, info)| (*objnum, info.pos))
        });
        let Some((objnum, pos)) = first else {
            return true;
        };
        let saved_pos = syntax.get_pos();
        syntax.set_pos(pos);
        let word_result = syntax.get_next_word();
        syntax.set_pos(saved_pos);
        // If the object number read doesn't match the one stored,
        // something is wrong with the cross reference table.
        word_result.is_number
            && !word_result.word.is_empty()
            && fxsys_atoui(word_result.word.as_bytes()) == objnum
    }

    /// `CPDF_Parser::LoadAllCrossRefTablesAndStreams`
    fn load_all_cross_ref_tables_and_streams(&self, xref_offset: FileSize) -> bool {
        let is_xref_stream = !self.load_cross_ref_table(xref_offset, /*skip=*/ true);
        if is_xref_stream {
            // Use a copy of `xref_offset`, as LoadCrossRefStream() may change it.
            let mut xref_offset_copy = xref_offset;
            if !self.load_cross_ref_stream(&mut xref_offset_copy, /*is_main_xref=*/ true) {
                return false;
            }

            // LoadCrossRefStream() sets the trailer when `is_main_xref` is true.
            // Thus no SetTrailer() call like the else-block below. Similarly,
            // LoadCrossRefStream() also calls SetObjectMapSize() itself, so no need to
            // call it again here.
        } else {
            let Some(trailer) = self.load_trailer() else {
                return false;
            };

            let xrefsize = trailer.get_direct_integer_for("Size");
            self.with_table_mut(|table| {
                table.set_trailer(Some(trailer), NO_TRAILER_OBJECT_NUMBER);
                if xrefsize > 0 && xrefsize <= MAX_XREF_SIZE {
                    table.set_object_map_size(xrefsize as u32);
                }
            });
        }

        let mut xref_list: Vec<FileSize> = Vec::new();
        let mut xref_stream_list: Vec<FileSize> = Vec::new();

        if is_xref_stream {
            xref_list.push(0);
            xref_stream_list.push(xref_offset);
        } else {
            let Some(trailer) = self.get_trailer() else {
                return false;
            };
            xref_list.push(xref_offset);
            xref_stream_list.push(FileSize::from(trailer.get_direct_integer_for("XRefStm")));
        }

        if !self.find_all_cross_reference_tables_and_stream(
            xref_offset,
            &mut xref_list,
            &mut xref_stream_list,
        ) {
            return false;
        }

        if xref_list[0] > 0 {
            if !self.load_cross_ref_table(xref_list[0], /*skip=*/ false) {
                return false;
            }

            if !self.verify_cross_ref_table() {
                return false;
            }
        }

        // Cross reference table entries take precedence over cross reference stream
        // entries. So process the stream entries first and then give the cross
        // reference tables a chance to overwrite them.
        //
        // XRefStm entries should only be used in update sections, so skip
        // `xref_stream_list.front()`.
        //
        // See details in ISO 32000-1:2008, section 7.5.8.4.
        for i in 1..xref_list.len() {
            if xref_stream_list[i] > 0
                && !self
                    .load_cross_ref_stream(&mut xref_stream_list[i], /*is_main_xref=*/ false)
            {
                return false;
            }
            if xref_list[i] > 0 && !self.load_cross_ref_table(xref_list[i], /*skip=*/ false) {
                return false;
            }
        }

        if is_xref_stream {
            self.object_stream_map.borrow_mut().clear();
            self.xref_stream.set(true);
        }

        true
    }

    /// `CPDF_Parser::LoadLinearizedAllCrossRefTable`
    fn load_linearized_all_cross_ref_table(&self, main_xref_offset: FileSize) -> bool {
        if !self.load_cross_ref_table(main_xref_offset, /*skip=*/ false) {
            return false;
        }

        let Some(main_trailer) = self.load_trailer() else {
            return false;
        };

        // GetTrailer() currently returns the first-page trailer.
        let Some(first_page_trailer) = self.get_trailer() else {
            return false;
        };
        if first_page_trailer.get_direct_integer_for("Size") == 0 {
            return false;
        }

        // Read /XRefStm from the first-page trailer. No need to read /Prev for the
        // first-page trailer, as the caller already did that and passed it in as
        // |main_xref_offset|.
        let xref_stm = FileSize::from(first_page_trailer.get_direct_integer_for("XRefStm"));
        let mut xref_list: Vec<FileSize> = vec![main_xref_offset];
        let mut xref_stream_list: Vec<FileSize> = vec![xref_stm];

        // Merge the trailers. Now GetTrailer() returns the merged trailer, where
        // /Prev is from the main-trailer.
        self.merge_table(
            CrossRefTable::with_trailer(Some(main_trailer), NO_TRAILER_OBJECT_NUMBER),
            /*new_is_top=*/ false,
        );

        if !self.find_all_cross_reference_tables_and_stream(
            main_xref_offset,
            &mut xref_list,
            &mut xref_stream_list,
        ) {
            return false;
        }

        // Unlike LoadAllCrossRefTablesAndStreams(), the first XRefStm entry in
        // `xref_stream_list` should be processed.
        if xref_stream_list[0] > 0
            && !self.load_cross_ref_stream(&mut xref_stream_list[0], /*is_main_xref=*/ false)
        {
            return false;
        }

        // Cross reference table entries take precedence over cross reference stream
        // entries. So process the stream entries first and then give the cross
        // reference tables a chance to overwrite them.
        for i in 1..xref_list.len() {
            if xref_stream_list[i] > 0
                && !self
                    .load_cross_ref_stream(&mut xref_stream_list[i], /*is_main_xref=*/ false)
            {
                return false;
            }
            if xref_list[i] > 0 && !self.load_cross_ref_table(xref_list[i], /*skip=*/ false) {
                return false;
            }
        }

        true
    }

    /// `CPDF_Parser::ParseAndAppendCrossRefSubsectionData`
    fn parse_and_append_cross_ref_subsection_data(
        &self,
        syntax: &SyntaxParser,
        start_objnum: u32,
        count: u32,
        out_objects: Option<&mut Vec<CrossRefObjData>>,
    ) -> bool {
        if count == 0 {
            return true;
        }

        // Each entry shall be exactly 20 byte.
        // A sample entry looks like:
        // "0000000000 00007 f\r\n"
        const ENTRY_SIZE: usize = 20;

        let Some(out_objects) = out_objects else {
            let pos = FileSize::from(count)
                .checked_mul(ENTRY_SIZE as FileSize)
                .and_then(|pos| pos.checked_add(syntax.get_pos()));
            let Some(pos) = pos else {
                return false;
            };
            syntax.set_pos(pos);
            return true;
        };
        let start_obj_index = out_objects.len();
        let Some(new_size) = start_obj_index.checked_add(count as usize) else {
            return false;
        };

        if new_size > MAX_XREF_SIZE as usize {
            return false;
        }

        let max_entries_in_file = syntax.get_document_size() / ENTRY_SIZE as FileSize;
        if new_size as u64 > max_entries_in_file.max(0) as u64 {
            return false;
        }

        out_objects.resize(new_size, CrossRefObjData::default());

        // The last byte stays 0, as the terminator that PDFium's buffer has.
        let mut buf = vec![0u8; 1024 * ENTRY_SIZE + 1];

        let mut entries_to_read = count;
        while entries_to_read > 0 {
            let entries_in_block = entries_to_read.min(1024);
            let bytes_to_read = entries_in_block as usize * ENTRY_SIZE;
            if !syntax.read_block(&mut buf[..bytes_to_read]) {
                return false;
            }

            for i in 0..entries_in_block {
                let i_object_index = count - entries_to_read + i;
                let Some(obj_data) = out_objects.get_mut(start_obj_index + i_object_index as usize)
                else {
                    return false;
                };
                let objnum = start_objnum.wrapping_add(i_object_index);
                obj_data.obj_num = objnum;
                let info = &mut obj_data.info;

                // As in PDFium, a number is read up to the first byte that
                // is not a digit, which can be after the entry.
                let entry = &buf[i as usize * ENTRY_SIZE..];
                if entry[17] == b'f' {
                    info.pos = 0;
                    info.type_ = ObjectType::Free;
                } else {
                    let offset = fxsys_atoi64(entry);
                    if offset == 0 {
                        for &c in &entry[..10] {
                            if !fxsys_is_decimal_digit(c) {
                                return false;
                            }
                        }
                    }

                    info.pos = offset;

                    // TODO(art-snake): The info.gennum is uint16_t, but version may be
                    // greater than max<uint16_t>. Need to solve this issue.
                    let version = string_to_int(&entry[11..]);
                    info.gennum = version as u16;
                    info.type_ = ObjectType::Normal;
                }
            }
            entries_to_read -= entries_in_block;
        }
        true
    }

    /// `CPDF_Parser::ParseCrossRefTable`
    fn parse_cross_ref_table(&self, mut out_objects: Option<&mut Vec<CrossRefObjData>>) -> bool {
        if let Some(out_objects) = out_objects.as_deref_mut() {
            out_objects.clear();
        }
        let Some(syntax) = self.syntax() else {
            return false;
        };

        if syntax.get_keyword() != "xref" {
            return false;
        }
        let mut result_objects: Vec<CrossRefObjData> = Vec::new();
        loop {
            let saved_pos = syntax.get_pos();
            let word_result = syntax.get_next_word();
            let word = &word_result.word;
            if word.is_empty() {
                return false;
            }

            if !word_result.is_number {
                syntax.set_pos(saved_pos);
                break;
            }

            let start_objnum = fxsys_atoui(word.as_bytes());
            if start_objnum > MAX_OBJECT_NUMBER {
                return false;
            }

            let count = syntax.get_direct_num();
            syntax.to_next_word();

            if !self.parse_and_append_cross_ref_subsection_data(
                &syntax,
                start_objnum,
                count,
                if out_objects.is_some() {
                    Some(&mut result_objects)
                } else {
                    None
                },
            ) {
                return false;
            }
        }
        if let Some(out_objects) = out_objects {
            *out_objects = result_objects;
        }
        true
    }

    /// `CPDF_Parser::LoadCrossRefTable`: reads the cross reference table at
    /// `pos`. With `skip` it is only read over, up to its trailer.
    pub(crate) fn load_cross_ref_table(&self, pos: FileSize, skip: bool) -> bool {
        let Some(syntax) = self.syntax() else {
            return false;
        };
        syntax.set_pos(pos);
        let mut objects: Vec<CrossRefObjData> = Vec::new();
        if !self.parse_cross_ref_table(if skip { None } else { Some(&mut objects) }) {
            return false;
        }

        self.merge_cross_ref_objects_data(&objects)
    }

    /// `CPDF_Parser::MergeCrossRefObjectsData`
    fn merge_cross_ref_objects_data(&self, objects: &[CrossRefObjData]) -> bool {
        self.with_table_mut(|table| {
            for obj in objects {
                match obj.info.type_ {
                    ObjectType::Free => {
                        if obj.info.gennum > 0 && !table.set_free(obj.obj_num, obj.info.gennum) {
                            return false;
                        }
                    }
                    ObjectType::Normal => {
                        if !table.add_normal(
                            obj.obj_num,
                            obj.info.gennum,
                            obj.info.is_object_stream_flag,
                            obj.info.pos,
                        ) {
                            return false;
                        }
                    }
                    ObjectType::Compressed => {
                        if !table.add_compressed(
                            obj.obj_num,
                            obj.info.archive_obj_num(),
                            obj.info.archive_obj_index(),
                        ) {
                            return false;
                        }
                    }
                }
            }
            true
        })
    }

    /// `CPDF_Parser::FindAllCrossReferenceTablesAndStream`
    fn find_all_cross_reference_tables_and_stream(
        &self,
        main_xref_offset: FileSize,
        xref_list: &mut Vec<FileSize>,
        xref_stream_list: &mut Vec<FileSize>,
    ) -> bool {
        let mut seen_xref_offset: BTreeSet<FileSize> = BTreeSet::new();
        seen_xref_offset.insert(main_xref_offset);

        // When the trailer doesn't have Prev entry or Prev entry value is not
        // numerical, GetDirectInteger() returns 0. Loading will end.
        let Some(trailer) = self.get_trailer() else {
            return false;
        };
        let mut xref_offset = FileSize::from(trailer.get_direct_integer_for("Prev"));
        while xref_offset > 0 {
            // Check for circular references.
            if seen_xref_offset.contains(&xref_offset) {
                return false;
            }

            seen_xref_offset.insert(xref_offset);

            // Use a copy of `xref_offset`, as LoadCrossRefStream() may change it.
            let mut xref_offset_copy = xref_offset;
            if self.load_cross_ref_stream(&mut xref_offset_copy, /*is_main_xref=*/ false) {
                // Since `xref_offset` points to a cross reference stream, mark it
                // accordingly.
                xref_list.insert(0, 0);
                xref_stream_list.insert(0, xref_offset);
                xref_offset = xref_offset_copy;

                // On success, LoadCrossRefStream() called CPDF_CrossRefTable::MergeUp()
                // when `is_main_xref` is false. Thus no explicit call here.
            } else {
                // SLOW ...
                self.load_cross_ref_table(xref_offset, /*skip=*/ true);

                let Some(trailer_dict) = self.load_trailer() else {
                    return false;
                };

                // The trailer for cross reference tables may point to a cross reference
                // stream as well.
                xref_list.insert(0, xref_offset);
                xref_stream_list.insert(0, FileSize::from(trailer_dict.get_integer_for("XRefStm")));
                xref_offset = FileSize::from(trailer_dict.get_direct_integer_for("Prev"));

                // SLOW ...
                self.merge_table(
                    CrossRefTable::with_trailer(Some(trailer_dict), NO_TRAILER_OBJECT_NUMBER),
                    /*new_is_top=*/ false,
                );
            }
        }
        true
    }

    /// `CPDF_Parser::RebuildCrossRef`: goes through the whole file and
    /// notes every "N G obj" and every trailer. This is what opens a file
    /// whose cross references are missing or wrong.
    pub(crate) fn rebuild_cross_ref(&self) -> bool {
        let Some(syntax) = self.syntax() else {
            return false;
        };
        let mut cross_ref_table = Some(Box::new(CrossRefTable::new()));

        const BUFFER_SIZE: u32 = 4096;
        syntax.set_read_buffer_size(BUFFER_SIZE);
        syntax.set_pos(0);

        let mut numbers: Vec<(u32, FileSize)> = Vec::new();
        loop {
            let result = syntax.get_next_word();
            let word = &result.word;
            if word.is_empty() {
                break;
            }

            if result.is_number {
                numbers.push((
                    fxsys_atoui(word.as_bytes()),
                    syntax.get_pos() - word.get_length() as FileSize,
                ));
                if numbers.len() > 2 {
                    numbers.remove(0);
                }
                continue;
            }

            if *word == "(" {
                syntax.read_string();
            } else if *word == "<" {
                syntax.read_hex_string();
            } else if *word == "trailer" {
                if let Some(trailer) = syntax.get_object_body(None) {
                    // Grab the object number from `trailer` before it is
                    // taken apart below.
                    let trailer_object_number = trailer.get_obj_num();
                    let trailer_dict = match &trailer {
                        Object::Stream(stream_trailer) => Some(stream_trailer.get_dict()),
                        _ => to_dictionary(Some(trailer)),
                    };
                    cross_ref_table = CrossRefTable::merge_up(
                        cross_ref_table,
                        Some(Box::new(CrossRefTable::with_trailer(
                            trailer_dict,
                            trailer_object_number,
                        ))),
                    );
                }
            } else if *word == "obj" && numbers.len() == 2 {
                let obj_pos = numbers[0].1;
                let obj_num = numbers[0].0;
                let gen_num = numbers[1].0;

                syntax.set_pos(obj_pos);
                let stream = to_stream(syntax.get_indirect_object(None, ParseType::Strict));

                if let Some(stream) = &stream
                    && stream.get_dict().get_name_for("Type") == "XRef"
                {
                    cross_ref_table = CrossRefTable::merge_up(
                        cross_ref_table,
                        Some(Box::new(CrossRefTable::with_trailer(
                            to_dictionary(Some(Object::from(stream.get_dict()).deep_clone())),
                            stream.get_obj_num(),
                        ))),
                    );
                }

                if let Some(table) = cross_ref_table.as_deref_mut()
                    // The generation number is cut to 16 bits, as the
                    // parameter of `AddNormal` cuts it.
                    && table.add_normal(
                        obj_num,
                        gen_num as u16,
                        /*is_object_stream=*/ false,
                        obj_pos,
                    )
                    && let Some(object_stream) = ObjectStream::create(stream)
                {
                    for (i, info) in object_stream.object_info().iter().enumerate() {
                        table.add_compressed(info.obj_num, obj_num, i as u32);
                    }
                }
            }
            numbers.clear();
        }

        {
            let mut slot = self.cross_ref_table.borrow_mut();
            let old = slot.take();
            *slot = CrossRefTable::merge_up(old, cross_ref_table);
        }
        // Resore default buffer size.
        syntax.set_read_buffer_size(FILE_BUF_SIZE as u32);

        self.get_trailer().is_some() && self.with_table(|table| !table.objects_info().is_empty())
    }

    /// `CPDF_Parser::LoadCrossRefStream`: reads the cross reference stream
    /// at `*pos`, and sets `*pos` to its /Prev.
    fn load_cross_ref_stream(&self, pos: &mut FileSize, is_main_xref: bool) -> bool {
        let Some(stream) = to_stream(self.parse_indirect_object_at(*pos, 0)) else {
            return false;
        };
        let stream_obj_num = stream.get_obj_num();
        if stream_obj_num == 0 {
            return false;
        }

        let dict = stream.get_dict();
        let prev = dict.get_integer_for("Prev");
        if prev < 0 {
            return false;
        }

        // If /Size is negative or way too big, then it is obvious wrong.
        // Immediately reject these cases, so `cross_ref_table_` does not get into a
        // bad state.
        //
        // For a /Size of 0 or other issues, just ignore them. See comments in the
        // for-loop below.
        let size = dict.get_integer_for("Size");
        if !(0..=MAX_XREF_SIZE).contains(&size) {
            return false;
        }

        *pos = FileSize::from(prev);

        let mut new_cross_ref_table = CrossRefTable::with_trailer(
            /*trailer=*/ to_dictionary(Some(Object::from(&dict).deep_clone())),
            /*trailer_object_number=*/ stream_obj_num,
        );
        if is_main_xref {
            new_cross_ref_table.set_object_map_size(size as u32);
            *self.cross_ref_table.borrow_mut() = Some(Box::new(new_cross_ref_table));
        } else {
            self.merge_table(new_cross_ref_table, /*new_is_top=*/ false);
        }

        let indices =
            get_cross_ref_stream_indices(dict.get_array_for("Index").as_deref(), size as u32);

        let field_widths = get_field_widths(dict.get_array_for("W").as_deref());
        if field_widths.len() < MIN_FIELD_COUNT {
            return false;
        }

        let mut acc_width: Option<u32> = Some(0);
        for &width in &field_widths {
            acc_width = acc_width.and_then(|acc| acc.checked_add(width));
        }
        let Some(total_width) = acc_width else {
            return false;
        };

        let mut acc = StreamAcc::new(stream);
        acc.load_all_data_filtered();

        let data_span = acc.get_span();
        let mut segindex: u32 = 0;
        for index in &indices {
            let seg_end = segindex
                .checked_add(index.obj_count)
                .and_then(|end| end.checked_mul(total_width));
            let Some(seg_end) = seg_end else {
                continue;
            };
            if seg_end as usize > data_span.len() {
                continue;
            }

            // Both products are at most `seg_end`.
            let seg_start = segindex as usize * total_width as usize;
            let seg_len = index.obj_count as usize * total_width as usize;
            let Some(seg_span) = data_span.get(seg_start..seg_start + seg_len) else {
                continue;
            };
            let Some(safe_new_size) = index.start_obj_num.checked_add(index.obj_count) else {
                continue;
            };

            // Until SetObjectMapSize() below has been called by a prior loop iteration,
            // `current_size` is based on the /Size value parsed in
            // LoadCrossRefStream(). PDFs may not always have the correct /Size. In this
            // case, other PDF implementations ignore the incorrect size, and PDFium
            // also ignores incorrect size in trailers for cross reference tables.
            let current_size = if self.with_table(|table| table.objects_info().is_empty()) {
                0
            } else {
                self.get_last_obj_num() + 1
            };
            // So allow `new_size` to be greater than `current_size`, but avoid going
            // over `kMaxXRefSize`. This works just fine because the loop below checks
            // against `kMaxObjectNumber`, and the two "max" constants are in sync.
            let new_size = safe_new_size.min(MAX_XREF_SIZE as u32);
            if new_size > current_size {
                self.with_table_mut(|table| table.set_object_map_size(new_size));
            }

            for i in 0..index.obj_count {
                let obj_num = index.start_obj_num + i;
                if obj_num > MAX_OBJECT_NUMBER {
                    break;
                }

                let entry_start = i as usize * total_width as usize;
                let Some(entry_span) =
                    seg_span.get(entry_start..entry_start + total_width as usize)
                else {
                    break;
                };
                self.process_cross_ref_stream_entry(entry_span, &field_widths, obj_num);
            }

            segindex += index.obj_count;
        }
        true
    }

    /// `CPDF_Parser::ProcessCrossRefStreamEntry`
    fn process_cross_ref_stream_entry(
        &self,
        entry_span: &[u8],
        field_widths: &[u32],
        obj_num: u32,
    ) {
        debug_assert!(field_widths.len() >= MIN_FIELD_COUNT);
        let type_ = if field_widths[0] != 0 {
            let cross_ref_stream_obj_type = get_first_xref_stream_entry(entry_span, field_widths);
            let Some(type_) = get_object_type_from_cross_ref_stream_type(cross_ref_stream_obj_type)
            else {
                return;
            };
            type_
        } else {
            // Per ISO 32000-1:2008 table 17, use the default value of 1 for the xref
            // stream entry when it is not specified. The `type` assignment is the
            // equivalent to calling GetObjectTypeFromCrossRefStreamType(1).
            ObjectType::Normal
        };

        if type_ == ObjectType::Free {
            let gen_num = get_third_xref_stream_entry(entry_span, field_widths);
            if let Ok(gen_num) = u16::try_from(gen_num) {
                self.with_table_mut(|table| table.set_free(obj_num, gen_num));
            }
            return;
        }

        if type_ == ObjectType::Normal {
            let offset = get_second_xref_stream_entry(entry_span, field_widths);
            let gen_num = get_third_xref_stream_entry(entry_span, field_widths);
            if let Ok(gen_num) = u16::try_from(gen_num) {
                self.with_table_mut(|table| {
                    table.add_normal(
                        obj_num,
                        gen_num,
                        /*is_object_stream=*/ false,
                        FileSize::from(offset),
                    )
                });
            }
            return;
        }

        debug_assert_eq!(type_, ObjectType::Compressed);
        let archive_obj_num = get_second_xref_stream_entry(entry_span, field_widths);
        if !self.is_valid_object_number(archive_obj_num) {
            return;
        }

        let archive_obj_index = get_third_xref_stream_entry(entry_span, field_widths);
        self.with_table_mut(|table| {
            table.add_compressed(obj_num, archive_obj_num, archive_obj_index)
        });
    }

    /// `CPDF_Parser::GetIDArray`: the /ID of the trailer.
    pub fn get_id_array(&self) -> Option<Rc<Array>> {
        self.get_trailer()?.get_array_for("ID")
    }

    /// `CPDF_Parser::GetRoot`
    pub(crate) fn get_root(&self) -> Option<Rc<Dictionary>> {
        self.objects_holder
            .get_or_parse_indirect_object(self.get_root_obj_num())?
            .get_dict()
    }

    /// `CPDF_Parser::GetEncryptDict`: the encryption dictionary, if the file
    /// is encrypted.
    pub fn get_encrypt_dict(&self) -> Option<Rc<Dictionary>> {
        let trailer = self.get_trailer()?;
        match trailer.get_object_for("Encrypt")? {
            Object::Dictionary(dict) => Some(dict),
            Object::Reference(reference) => to_dictionary(
                self.objects_holder
                    .get_or_parse_indirect_object(reference.get_ref_obj_num()),
            ),
            _ => None,
        }
    }

    /// `CPDF_Parser::GetPassword`
    pub fn get_password(&self) -> ByteString {
        self.password.borrow().clone()
    }

    /// `CPDF_Parser::SetPassword`
    fn set_password(&self, password: &ByteString) {
        *self.password.borrow_mut() = password.clone();
    }

    /// `CPDF_Parser::GetEncodedPassword`: the password in the encoding in
    /// which it was accepted. The password as it is if the file is not
    /// encrypted (where PDFium does not allow the call).
    pub fn get_encoded_password(&self) -> ByteString {
        let password = self.get_password();
        match self.get_security_handler() {
            Some(handler) => handler.get_encoded_password(password.as_bytes()),
            None => password,
        }
    }

    /// `CPDF_Parser::GetTrailer`: the trailer: that of the last cross
    /// reference section, with what older ones add to it.
    pub fn get_trailer(&self) -> Option<Rc<Dictionary>> {
        self.with_table(|table| table.trailer().cloned())
    }

    /// `CPDF_Parser::GetMutableTrailerForTesting`
    pub fn get_mutable_trailer_for_testing(&self) -> Option<Rc<Dictionary>> {
        self.get_trailer()
    }

    /// `CPDF_Parser::GetTrailerObjectNumber`: the object number of the cross
    /// reference stream that the trailer is from, 0 for a "trailer".
    pub fn get_trailer_object_number(&self) -> u32 {
        self.with_table(|table| table.trailer_object_number())
    }

    /// `CPDF_Parser::GetCombinedTrailer`: a copy of the trailer.
    pub fn get_combined_trailer(&self) -> Option<Rc<Dictionary>> {
        to_dictionary(Some(Object::from(self.get_trailer()?).deep_clone()))
    }

    /// `CPDF_Parser::GetLastXRefOffset`
    pub fn get_last_xref_offset(&self) -> FileSize {
        self.last_xref_offset.get()
    }

    /// `CPDF_Parser::GetInfoObjNum`: the object number that the trailer's
    /// /Info refers to, or [`INVALID_OBJ_NUM`].
    pub fn get_info_obj_num(&self) -> u32 {
        let reference = to_reference(
            self.get_trailer()
                .and_then(|trailer| trailer.get_object_for("Info")),
        );
        reference.map_or(INVALID_OBJ_NUM, |reference| reference.get_ref_obj_num())
    }

    /// `CPDF_Parser::GetRootObjNum`: the object number that the trailer's
    /// /Root refers to, or [`INVALID_OBJ_NUM`].
    pub fn get_root_obj_num(&self) -> u32 {
        let reference = to_reference(
            self.get_trailer()
                .and_then(|trailer| trailer.get_object_for("Root")),
        );
        reference.map_or(INVALID_OBJ_NUM, |reference| reference.get_ref_obj_num())
    }

    /// `CPDF_Parser::ParseIndirectObject`: parses the object with this
    /// number from the file, and decrypts it. This is what the document's
    /// object holder calls the first time an object is asked for.
    pub fn parse_indirect_object(&self, objnum: u32) -> Option<Object> {
        if !self.is_valid_object_number(objnum) {
            return None;
        }

        // Prevent circular parsing the same object.
        if self.parsing_obj_nums.borrow().contains(&objnum) {
            return None;
        }

        let _local_insert = ScopedSetInsertion::new(&self.parsing_obj_nums, objnum);
        let info = self.with_table(|table| table.get_object_info(objnum).copied())?;
        match info.type_ {
            ObjectType::Free => None,
            ObjectType::Normal => {
                if info.pos <= 0 {
                    return None;
                }
                self.parse_indirect_object_at(info.pos, objnum)
            }
            ObjectType::Compressed => {
                let obj_stream = self.get_object_stream(info.archive_obj_num())?;
                obj_stream.parse_object(
                    Some(&self.objects_holder),
                    objnum,
                    info.archive_obj_index(),
                )
            }
        }
    }

    /// `CPDF_Parser::GetObjectStream`
    fn get_object_stream(&self, object_number: u32) -> Option<Rc<ObjectStream>> {
        // Prevent circular parsing the same object.
        if self.parsing_obj_nums.borrow().contains(&object_number) {
            return None;
        }

        if let Some(found) = self.object_stream_map.borrow().get(&object_number) {
            return found.clone();
        }

        let info = self.with_table(|table| table.get_object_info(object_number).copied())?;
        if !info.is_object_stream_flag {
            return None;
        }

        let object_pos = info.pos;
        if object_pos <= 0 {
            return None;
        }

        // Keep track of `object_number` before doing more parsing.
        let _local_insert = ScopedSetInsertion::new(&self.parsing_obj_nums, object_number);

        let object = self.parse_indirect_object_at(object_pos, object_number)?;

        let objs_stream: Option<Rc<ObjectStream>> =
            ObjectStream::create(to_stream(Some(object))).map(Rc::from);
        self.object_stream_map
            .borrow_mut()
            .insert(object_number, objs_stream.clone());
        objs_stream
    }

    /// `CPDF_Parser::ParseIndirectObjectAt`
    fn parse_indirect_object_at(&self, pos: FileSize, objnum: u32) -> Option<Object> {
        let syntax = self.syntax()?;
        let saved_pos = syntax.get_pos();
        syntax.set_pos(pos);

        let result = syntax.get_indirect_object(Some(&self.objects_holder), ParseType::Loose);
        syntax.set_pos(saved_pos);
        if let Some(result) = &result
            && objnum != 0
            && result.get_obj_num() != objnum
        {
            return None;
        }

        let security_handler = self.get_security_handler();
        if let Some(crypto_handler) = security_handler
            .as_ref()
            .and_then(|handler| handler.get_crypto_handler())
            && objnum != self.metadata_objnum.get()
            && !crypto_handler.decrypt_object_tree(result.as_ref())
        {
            return None;
        }
        result
    }

    /// `CPDF_Parser::ParseIndirectObjectAtForTesting`
    pub fn parse_indirect_object_at_for_testing(&self, pos: FileSize) -> Option<Object> {
        self.parse_indirect_object_at(pos, 0)
    }

    /// `CPDF_Parser::GetSecurityHandler`: the security handler, if the file
    /// is encrypted and the password was accepted.
    pub fn get_security_handler(&self) -> Option<Rc<SecurityHandler>> {
        self.security_handler.borrow().clone()
    }

    /// `CPDF_Parser::GetFileVersion`: 17 for "%PDF-1.7".
    pub fn get_file_version(&self) -> i32 {
        self.file_version.get()
    }

    /// `CPDF_Parser::IsXRefStream`: whether the newest cross reference
    /// section is a stream.
    pub fn is_xref_stream(&self) -> bool {
        self.xref_stream.get()
    }

    /// `CPDF_Parser::GetDocumentSize`
    pub fn get_document_size(&self) -> FileSize {
        self.syntax().map_or(0, |syntax| syntax.get_document_size())
    }

    /// `CPDF_Parser::GetFirstPageNo`
    pub fn get_first_page_no(&self) -> u32 {
        self.get_linearized_header()
            .map_or(0, |linearized| linearized.get_first_page_no())
    }

    /// `CPDF_Parser::GetLinearizedHeader`: the linearization dictionary, if
    /// the file was opened with
    /// [`start_linearized_parse`](Self::start_linearized_parse) and has one.
    pub fn get_linearized_header(&self) -> Option<Rc<LinearizedHeader>> {
        self.linearized.borrow().clone()
    }

    /// `CPDF_Parser::SetLinearizedHeaderForTesting`
    pub fn set_linearized_header_for_testing(&self, linearized: Option<Box<LinearizedHeader>>) {
        *self.linearized.borrow_mut() = linearized.map(Rc::from);
    }

    /// `CPDF_Parser::xref_table_rebuilt`: whether the cross references were
    /// found by going through the file, because those of the file were
    /// missing or wrong.
    pub fn xref_table_rebuilt(&self) -> bool {
        self.xref_table_rebuilt.get()
    }

    /// `CPDF_Parser::LoadTrailer`
    fn load_trailer(&self) -> Option<Rc<Dictionary>> {
        let syntax = self.syntax()?;
        if syntax.get_keyword() != "trailer" {
            return None;
        }

        to_dictionary(syntax.get_object_body(Some(&self.objects_holder)))
    }

    /// `CPDF_Parser::GetPermissions`: the permissions of the encryption
    /// dictionary; all of them if the file is not encrypted. When
    /// `get_owner_perms` is true, returns full permissions if unlocked by
    /// owner.
    pub fn get_permissions(&self, get_owner_perms: bool) -> u32 {
        match self.get_security_handler() {
            Some(handler) => handler.get_permissions(get_owner_perms),
            None => 0xFFFF_FFFF,
        }
    }

    /// `CPDF_Parser::ParseLinearizedHeader`
    pub(crate) fn parse_linearized_header(&self) -> Option<Box<LinearizedHeader>> {
        LinearizedHeader::parse(&*self.syntax()?)
    }

    /// `CPDF_Parser::StartLinearizedParse`: as
    /// [`start_parse`](Self::start_parse), but if the file is linearized
    /// only the cross references of the first page are read;
    /// [`load_linearized_main_xref_table`](Self::load_linearized_main_xref_table)
    /// reads the others.
    pub fn start_linearized_parse(
        &self,
        validator: Rc<ReadValidator>,
        password: &ByteString,
    ) -> Result<(), ParseError> {
        debug_assert!(!self.has_parsed.get());
        debug_assert!(!self.xref_table_rebuilt.get());
        self.set_password(password);
        self.xref_stream.set(false);
        self.last_xref_offset.set(0);

        if !self.init_syntax_parser(validator) {
            return Err(ParseError::Format);
        }

        let linearized = self.parse_linearized_header();
        let Some(linearized) = linearized else {
            return self.start_parse_internal();
        };
        let linearized: Rc<LinearizedHeader> = Rc::from(linearized);
        *self.linearized.borrow_mut() = Some(Rc::clone(&linearized));

        self.has_parsed.set(true);

        self.last_xref_offset.set(linearized.get_last_xref_offset());
        let mut first_xref_offset = self.last_xref_offset.get();
        let loaded_xref_table = self.load_cross_ref_table(first_xref_offset, /*skip=*/ false);
        if !loaded_xref_table
            && !self.load_cross_ref_stream(&mut first_xref_offset, /*is_main_xref=*/ true)
        {
            if !self.rebuild_cross_ref() {
                return Err(ParseError::Format);
            }

            self.xref_table_rebuilt.set(true);
            self.last_xref_offset.set(0);
        }
        if loaded_xref_table {
            let Some(trailer) = self.load_trailer() else {
                return Ok(());
            };

            let xrefsize = trailer.get_direct_integer_for("Size");
            self.with_table_mut(|table| table.set_trailer(Some(trailer), NO_TRAILER_OBJECT_NUMBER));
            if xrefsize > 0 {
                // Check if `xrefsize` is correct. If it is incorrect, give up and rebuild
                // the xref table.
                let expected_last_obj_num = xrefsize as u32 - 1;
                if self.get_last_obj_num() != expected_last_obj_num && !self.rebuild_cross_ref() {
                    return Err(ParseError::Format);
                }
            }
        }

        self.set_encrypt_handler()?;

        if self.get_root().is_none() || !self.try_init() {
            if self.xref_table_rebuilt.get() {
                return Err(ParseError::Format);
            }

            self.release_encrypt_handler();
            if !self.rebuild_cross_ref() {
                return Err(ParseError::Format);
            }

            self.set_encrypt_handler()?;

            self.try_init();
            if self.get_root().is_none() {
                return Err(ParseError::Format);
            }
        }

        self.finish_start_parse(true)
    }

    /// `CPDF_Parser::LoadLinearizedAllCrossRefStream`
    fn load_linearized_all_cross_ref_stream(&self, main_xref_offset: FileSize) -> bool {
        let mut xref_offset = main_xref_offset;
        if !self.load_cross_ref_stream(&mut xref_offset, /*is_main_xref=*/ false) {
            return false;
        }

        let mut seen_xref_offset: BTreeSet<FileSize> = BTreeSet::new();
        while xref_offset != 0 {
            seen_xref_offset.insert(xref_offset);
            if !self.load_cross_ref_stream(&mut xref_offset, /*is_main_xref=*/ false) {
                return false;
            }

            // Check for circular references.
            if seen_xref_offset.contains(&xref_offset) {
                return false;
            }
        }
        self.object_stream_map.borrow_mut().clear();
        self.xref_stream.set(true);
        true
    }

    /// `CPDF_Parser::LoadLinearizedMainXRefTable`: for a linearized file,
    /// reads the cross references that are at the end of the file.
    pub fn load_linearized_main_xref_table(&self) -> Result<(), ParseError> {
        let Some(trailer) = self.get_trailer() else {
            return Err(ParseError::Format);
        };
        let main_xref_offset = FileSize::from(trailer.get_integer_for("Prev"));
        if main_xref_offset < 0 {
            return Err(ParseError::Format);
        }

        if main_xref_offset == 0 {
            return Ok(());
        }

        // `AutoRestorer<uint32_t> save_metadata_objnum(&metadata_objnum_, 0)`
        let saved_metadata_objnum = self.metadata_objnum.replace(0);
        self.object_stream_map.borrow_mut().clear();

        let loaded = self.load_linearized_all_cross_ref_table(main_xref_offset)
            || self.load_linearized_all_cross_ref_stream(main_xref_offset);
        self.metadata_objnum.set(saved_metadata_objnum);
        if !loaded {
            self.last_xref_offset.set(0);
            return Err(ParseError::Format);
        }

        Ok(())
    }

    /// `CPDF_Parser::SetSyntaxParserForTesting`
    pub fn set_syntax_parser_for_testing(&self, parser: SyntaxParser) {
        *self.syntax.borrow_mut() = Some(Rc::new(parser));
    }

    /// `CPDF_Parser::GetCrossRefTableForTesting`: calls `f` with the cross
    /// reference table.
    pub fn with_cross_ref_table_for_testing<R>(&self, f: impl FnOnce(&CrossRefTable) -> R) -> R {
        self.with_table(f)
    }

    /// `CPDF_Parser::GetTrailerEnds`: the offsets at which the sections of
    /// the file end: after each "%%EOF" that follows a trailer or a cross
    /// reference stream.
    pub fn get_trailer_ends(&self) -> Vec<u32> {
        let Some(syntax) = self.syntax() else {
            return Vec::new();
        };
        let trailer_ends: Rc<RefCell<Vec<u32>>> = Rc::new(RefCell::new(Vec::new()));
        syntax.set_trailer_ends(Some(Rc::clone(&trailer_ends)));

        // Traverse the document.
        syntax.set_pos(0);
        loop {
            let mut word_result = syntax.get_next_word();
            if word_result.is_number {
                // The object number was read. Read the generation number.
                word_result = syntax.get_next_word();
                if !word_result.is_number {
                    break;
                }

                word_result = syntax.get_next_word();
                if word_result.word != "obj" {
                    break;
                }

                syntax.get_object_body(None);

                word_result = syntax.get_next_word();
                if word_result.word != "endobj" {
                    break;
                }
            } else if word_result.word == "trailer" {
                syntax.get_object_body(None);
            } else if word_result.word == "startxref" {
                syntax.get_next_word();
            } else if word_result.word == "xref" {
                loop {
                    word_result = syntax.get_next_word();
                    if word_result.word.is_empty() || word_result.word == "startxref" {
                        break;
                    }
                }
                syntax.get_next_word();
            } else {
                break;
            }
        }

        // Stop recording trailer ends.
        syntax.set_trailer_ends(None);
        trailer_ends.take()
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/parser/cpdf_parser_unittest.cpp

    use super::*;
    use crate::test_support::test_file_path;
    use fxcrt::stream::{FileAccessStream, ReadOnlySpanStream};

    struct OffsetAndType {
        offset: FileSize,
        type_: ObjectType,
    }

    fn get_obj_info(parser: &Parser, obj_num: u32) -> ObjectInfo {
        parser.with_cross_ref_table_for_testing(|table| {
            table.get_object_info(obj_num).copied().unwrap_or_default()
        })
    }

    /// `operator==(const CPDF_CrossRefTable::ObjectInfo&, ...)` of the test.
    fn info_eq(lhs: &ObjectInfo, rhs: &ObjectInfo) -> bool {
        if lhs.type_ != rhs.type_ {
            return false;
        }
        if lhs.gennum != rhs.gennum {
            return false;
        }
        match lhs.type_ {
            ObjectType::Free => true,
            ObjectType::Normal => lhs.pos == rhs.pos,
            ObjectType::Compressed => {
                lhs.archive_obj_num() == rhs.archive_obj_num()
                    && lhs.archive_obj_index() == rhs.archive_obj_index()
            }
        }
    }

    fn normal(pos: FileSize) -> ObjectInfo {
        ObjectInfo {
            type_: ObjectType::Normal,
            pos,
            ..ObjectInfo::default()
        }
    }

    fn assert_objects_info(parser: &Parser, expected: &[(u32, ObjectInfo)]) {
        parser.with_cross_ref_table_for_testing(|table| {
            let actual: Vec<(u32, ObjectInfo)> = table
                .objects_info()
                .iter()
                .map(|(objnum, info)| (*objnum, *info))
                .collect();
            assert_eq!(actual.len(), expected.len(), "{actual:?}");
            for (actual, expected) in actual.iter().zip(expected) {
                assert_eq!(actual.0, expected.0, "{actual:?}");
                assert!(info_eq(&actual.1, &expected.1), "{actual:?} {expected:?}");
            }
        });
    }

    /// `CPDF_TestParser`: a wrapper to help test member functions of
    /// `CPDF_Parser`. The object holder of the parser stands for
    /// `TestObjectsHolder`.
    struct TestParser {
        parser: Parser,
    }

    impl TestParser {
        fn new() -> Self {
            TestParser {
                parser: Parser::new(),
            }
        }

        // Setup reading from a file and initial states.
        fn init_test_from_file(&self, path: &str) -> bool {
            let Ok(file_access) = FileAccessStream::create_from_filename(path) else {
                return false;
            };

            // For the test file, the header is set at the beginning.
            self.parser
                .set_syntax_parser_for_testing(SyntaxParser::new(Rc::new(file_access)));
            true
        }

        // Setup reading from a buffer and initial states.
        fn init_test_from_buffer_with_offset(
            &self,
            buffer: &[u8],
            header_offset: FileSize,
        ) -> bool {
            self.parser
                .set_syntax_parser_for_testing(SyntaxParser::with_validator(
                    ReadValidator::new(Rc::new(ReadOnlySpanStream::new(Vec::from(buffer)))),
                    header_offset,
                ));
            true
        }

        fn init_test_from_buffer(&self, buffer: &[u8]) -> bool {
            self.init_test_from_buffer_with_offset(buffer, 0 /*header_offset*/)
        }
    }

    #[test]
    fn parser_test_rebuild_cross_ref_correctly() {
        let parser = TestParser::new();
        let test_file = test_file_path("parser_rebuildxref_correct.pdf");
        assert!(parser.init_test_from_file(&test_file), "{test_file}");

        assert!(parser.parser.rebuild_cross_ref());
        const OFFSETS: [FileSize; 7] = [0, 15, 61, 154, 296, 374, 450];
        const VERSIONS: [u16; 7] = [0, 0, 2, 4, 6, 8, 0];
        for (i, offset) in OFFSETS.iter().enumerate() {
            assert_eq!(get_obj_info(&parser.parser, i as u32).pos, *offset);
        }
        for (i, version) in VERSIONS.iter().enumerate() {
            assert_eq!(get_obj_info(&parser.parser, i as u32).gennum, *version);
        }

        assert_eq!(parser.parser.get_trailer_object_number(), 0);
    }

    #[test]
    fn parser_test_rebuild_cross_ref_failed() {
        let parser = TestParser::new();
        let test_file = test_file_path("parser_rebuildxref_error_notrailer.pdf");
        assert!(parser.init_test_from_file(&test_file), "{test_file}");

        assert!(!parser.parser.rebuild_cross_ref());
    }

    fn check_load_cross_ref_table(xref_table: &[u8], expected: &[OffsetAndType]) {
        let parser = TestParser::new();
        assert!(parser.init_test_from_buffer(xref_table));

        assert!(
            parser
                .parser
                .load_cross_ref_table(/*pos=*/ 0, /*skip=*/ false)
        );
        for (i, expected) in expected.iter().enumerate() {
            assert_eq!(get_obj_info(&parser.parser, i as u32).pos, expected.offset);
            assert_eq!(get_obj_info(&parser.parser, i as u32).type_, expected.type_);
        }
    }

    #[test]
    fn parser_test_load_cross_ref_table() {
        const fn free() -> OffsetAndType {
            OffsetAndType {
                offset: 0,
                type_: ObjectType::Free,
            }
        }
        const fn normal(offset: FileSize) -> OffsetAndType {
            OffsetAndType {
                offset,
                type_: ObjectType::Normal,
            }
        }
        // The C++ arrays include the terminating NUL.
        {
            const XREF_TABLE: &[u8] = b"xref \n\
                0 6 \n\
                0000000003 65535 f \n\
                0000000017 00000 n \n\
                0000000081 00000 n \n\
                0000000000 00007 f \n\
                0000000331 00000 n \n\
                0000000409 00000 n \n\
                trail\0"; // Needed to end cross ref table reading.
            check_load_cross_ref_table(
                XREF_TABLE,
                &[
                    free(),
                    normal(17),
                    normal(81),
                    free(),
                    normal(331),
                    normal(409),
                ],
            );
        }
        {
            const XREF_TABLE: &[u8] = b"xref \n\
                0 1 \n\
                0000000000 65535 f \n\
                3 1 \n\
                0000025325 00000 n \n\
                8 2 \n\
                0000025518 00002 n \n\
                0000025635 00000 n \n\
                12 1 \n\
                0000025777 00000 n \n\
                trail\0"; // Needed to end cross ref table reading.
            check_load_cross_ref_table(
                XREF_TABLE,
                &[
                    free(),
                    free(),
                    free(),
                    normal(25325),
                    free(),
                    free(),
                    free(),
                    free(),
                    normal(25518),
                    normal(25635),
                    free(),
                    free(),
                    normal(25777),
                ],
            );
        }
        {
            const XREF_TABLE: &[u8] = b"xref \n\
                0 1 \n\
                0000000000 65535 f \n\
                3 1 \n\
                0000025325 00000 n \n\
                8 2 \n\
                0000000000 65535 f \n\
                0000025635 00000 n \n\
                12 1 \n\
                0000025777 00000 n \n\
                trail\0"; // Needed to end cross ref table reading.
            check_load_cross_ref_table(
                XREF_TABLE,
                &[
                    free(),
                    free(),
                    free(),
                    normal(25325),
                    free(),
                    free(),
                    free(),
                    free(),
                    free(),
                    normal(25635),
                    free(),
                    free(),
                    normal(25777),
                ],
            );
        }
        {
            const XREF_TABLE: &[u8] = b"xref \n\
                0 7 \n\
                0000000002 65535 f \n\
                0000000023 00000 n \n\
                0000000003 65535 f \n\
                0000000004 65535 f \n\
                0000000000 65535 f \n\
                0000000045 00000 n \n\
                0000000179 00000 n \n\
                trail\0"; // Needed to end cross ref table reading.
            check_load_cross_ref_table(
                XREF_TABLE,
                &[
                    free(),
                    normal(23),
                    free(),
                    free(),
                    free(),
                    normal(45),
                    normal(179),
                ],
            );
        }
        {
            // Regression test for https://crbug.com/945624 - Make sure the parser
            // can correctly handle table sizes that are multiples of the read size,
            // which is 1024.
            let mut xref_table = String::from("xref \n 0 2048 \n");
            xref_table.reserve(41000);
            for i in 0..2048 {
                xref_table += &format!("{:010} 00000 n \n", i + 1);
            }
            xref_table += "trail"; // Needed to end cross ref table reading.
            let parser = TestParser::new();
            assert!(parser.init_test_from_buffer(xref_table.as_bytes()));

            assert!(
                parser
                    .parser
                    .load_cross_ref_table(/*pos=*/ 0, /*skip=*/ false)
            );
            for i in 0..2048u32 {
                assert_eq!(get_obj_info(&parser.parser, i).pos, FileSize::from(i) + 1);
                assert_eq!(get_obj_info(&parser.parser, i).type_, ObjectType::Normal);
            }
        }
    }

    #[test]
    fn parser_test_parse_start_xref() {
        let parser = TestParser::new();
        let test_file = test_file_path("annotation_stamp_with_ap.pdf");
        assert!(parser.init_test_from_file(&test_file), "{test_file}");

        assert_eq!(parser.parser.parse_start_xref(), 100940);
        let cross_ref_stream_obj = parser
            .parser
            .parse_indirect_object_at_for_testing(100940)
            .unwrap();
        assert_eq!(cross_ref_stream_obj.get_obj_num(), 75);
    }

    fn read_with_header_offset(name: &str, header_offset: usize) -> Vec<u8> {
        let test_file = test_file_path(name);
        let file_access = FileAccessStream::create_from_filename(&test_file).unwrap();
        let mut data = vec![0u8; file_access.get_size() as usize + header_offset];
        assert!(file_access.read_block_at_offset(&mut data[header_offset..], 0));
        data
    }

    #[test]
    fn parser_test_parse_start_xref_with_header_offset() {
        const TEST_HEADER_OFFSET: usize = 765;
        let data = read_with_header_offset("annotation_stamp_with_ap.pdf", TEST_HEADER_OFFSET);
        let parser = TestParser::new();
        parser.init_test_from_buffer_with_offset(&data, TEST_HEADER_OFFSET as FileSize);

        assert_eq!(parser.parser.parse_start_xref(), 100940);
        let cross_ref_stream_obj = parser
            .parser
            .parse_indirect_object_at_for_testing(100940)
            .unwrap();
        assert_eq!(cross_ref_stream_obj.get_obj_num(), 75);
    }

    #[test]
    fn parser_test_parse_linearized_with_header_offset() {
        const TEST_HEADER_OFFSET: usize = 765;
        let data = read_with_header_offset("linearized.pdf", TEST_HEADER_OFFSET);
        let parser = TestParser::new();
        parser.init_test_from_buffer_with_offset(&data, TEST_HEADER_OFFSET as FileSize);
        assert!(parser.parser.parse_linearized_header().is_some());

        assert_eq!(parser.parser.get_trailer_object_number(), 0);
    }

    #[test]
    fn parser_test_bad_start_xref_should_not_build_cross_ref_table() {
        const DATA: &[u8] = b"%PDF1-7 0 obj <</Size 2 /W [0 0 0]\n>>\n\
            stream\n\
            aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n\
            endstream\n\
            endobj\n\
            startxref\n\
            6\n\
            %%EOF\n\0";
        let parser = TestParser::new();
        assert!(parser.init_test_from_buffer(DATA));
        assert_eq!(
            parser.parser.start_parse_internal(),
            Err(ParseError::Format)
        );
        assert_objects_info(&parser.parser, &[]);
    }

    /// `ParserXRefTest`: satisfy `CPDF_Parser`'s checks, so the test data
    /// below can concentrate on the /XRef stream and avoid also providing
    /// other valid dictionaries.
    fn parser_xref_test() -> TestParser {
        let parser = TestParser::new();
        let dummy_root = Dictionary::new();
        parser
            .parser
            .objects_holder()
            .set_parse_indirect_object(move |_| Some(Object::from(&dummy_root)));
        parser
    }

    #[test]
    fn parser_xref_test_xref_object_highest_index() {
        // The object number will reach `kMaxObjectNumber`.
        assert_eq!(MAX_OBJECT_NUMBER, 25165824);

        const DATA: &[u8] = b"%PDF1-7\n%\xa0\xf2\xa4\xf4\n\
            7 0 obj <<\n\
            \x20 /Filter /ASCIIHexDecode\n\
            \x20 /Index [25165824 1]\n\
            \x20 /Root 1 0 R\n\
            \x20 /Size 25165825\n\
            \x20 /W [1 1 1]\n\
            >>\n\
            stream\n\
            01 00 00\n\
            endstream\n\
            endobj\n\
            startxref\n\
            14\n\
            %%EOF\n\0";
        let parser = parser_xref_test();
        assert!(parser.init_test_from_buffer(DATA));
        assert_eq!(parser.parser.start_parse_internal(), Ok(()));
        assert!(!parser.parser.xref_table_rebuilt());
        assert_objects_info(&parser.parser, &[(25165824, normal(0))]);
    }

    #[test]
    fn parser_xref_test_xref_object_indices_too_big() {
        // Since /Index starts at 25165824, the object number will go past
        // `kMaxObjectNumber`.
        assert_eq!(MAX_OBJECT_NUMBER, 25165824);

        const DATA: &[u8] = b"%PDF1-7\n%\xa0\xf2\xa4\xf4\n\
            7 0 obj <<\n\
            \x20 /Filter /ASCIIHexDecode\n\
            \x20 /Index [25165824 2]\n\
            \x20 /Root 1 0 R\n\
            \x20 /Size 25165826\n\
            \x20 /W [1 1 1]\n\
            >>\n\
            stream\n\
            01 00 00\n\
            01 0F 00\n\
            01 12 00\n\
            endstream\n\
            endobj\n\
            startxref\n\
            14\n\
            %%EOF\n\0";
        let parser = parser_xref_test();
        assert!(parser.init_test_from_buffer(DATA));
        assert_eq!(
            parser.parser.start_parse_internal(),
            Err(ParseError::Format)
        );
    }

    #[test]
    fn parser_xref_test_xref_has_invalid_archive_object_number() {
        // 0xFF in the first object in the xref object stream is invalid.
        const DATA: &[u8] = b"%PDF1-7\n%\xa0\xf2\xa4\xf4\n\
            7 0 obj <<\n\
            \x20 /Filter /ASCIIHexDecode\n\
            \x20 /Root 1 0 R\n\
            \x20 /Size 3\n\
            \x20 /W [1 1 1]\n\
            >>\n\
            stream\n\
            02 FF 00\n\
            01 0F 00\n\
            01 12 00\n\
            endstream\n\
            endobj\n\
            startxref\n\
            14\n\
            %%EOF\n\0";
        let parser = parser_xref_test();
        assert!(parser.init_test_from_buffer(DATA));
        assert_eq!(parser.parser.start_parse_internal(), Ok(()));
        assert!(!parser.parser.xref_table_rebuilt());

        assert_eq!(parser.parser.get_trailer_object_number(), 7);

        // The expectation is for the parser to skip over the first object, and
        // continue parsing the remaining objects. So these are the second and third
        // objects.
        assert_objects_info(&parser.parser, &[(1, normal(15)), (2, normal(18))]);
    }

    #[test]
    fn parser_xref_test_xref_has_invalid_object_type() {
        // The XRef object is a dictionary and not a stream.
        const DATA: &[u8] = b"%PDF1-7\n%\xa0\xf2\xa4\xf4\n\
            7 0 obj <<\n\
            \x20 /Filter /ASCIIHexDecode\n\
            \x20 /Root 1 0 R\n\
            \x20 /Size 3\n\
            \x20 /W [1 1 1]\n\
            >>\n\
            endobj\n\
            startxref\n\
            14\n\
            %%EOF\n\0";
        let parser = parser_xref_test();
        assert!(parser.init_test_from_buffer(DATA));
        assert_eq!(
            parser.parser.start_parse_internal(),
            Err(ParseError::Format)
        );
    }

    #[test]
    fn parser_xref_test_xref_has_invalid_prev_value() {
        // The /Prev value is an absolute offset, so it should never be negative.
        const DATA: &[u8] = b"%PDF1-7\n%\xa0\xf2\xa4\xf4\n\
            7 0 obj <<\n\
            \x20 /Filter /ASCIIHexDecode\n\
            \x20 /Root 1 0 R\n\
            \x20 /Size 3\n\
            \x20 /W [1 1 1]\n\
            \x20 /Prev -1\n\
            >>\n\
            stream\n\
            02 FF 00\n\
            01 0F 00\n\
            01 12 00\n\
            endstream\n\
            endobj\n\
            startxref\n\
            14\n\
            %%EOF\n\0";
        let parser = parser_xref_test();
        assert!(parser.init_test_from_buffer(DATA));
        assert_eq!(
            parser.parser.start_parse_internal(),
            Err(ParseError::Format)
        );
    }

    #[test]
    fn parser_xref_test_xref_has_invalid_size_value() {
        // The /Size value should never be negative.
        const DATA: &[u8] = b"%PDF1-7\n%\xa0\xf2\xa4\xf4\n\
            7 0 obj <<\n\
            \x20 /Filter /ASCIIHexDecode\n\
            \x20 /Root 1 0 R\n\
            \x20 /Size 3\n\
            \x20 /W [1 1 1]\n\
            \x20 /Size -1\n\
            >>\n\
            stream\n\
            02 FF 00\n\
            01 0F 00\n\
            01 12 00\n\
            endstream\n\
            endobj\n\
            startxref\n\
            14\n\
            %%EOF\n\0";
        let parser = parser_xref_test();
        assert!(parser.init_test_from_buffer(DATA));
        assert_eq!(
            parser.parser.start_parse_internal(),
            Err(ParseError::Format)
        );
    }

    #[test]
    fn parser_xref_test_xref_has_zero_size_value() {
        const DATA: &[u8] = b"%PDF1-7\n%\xa0\xf2\xa4\xf4\n\
            7 0 obj <<\n\
            \x20 /Filter /ASCIIHexDecode\n\
            \x20 /Root 1 0 R\n\
            \x20 /Size 0\n\
            \x20 /W [1 1 1]\n\
            \x20 /Size 0\n\
            >>\n\
            stream\n\
            02 FF 00\n\
            01 0F 00\n\
            01 12 00\n\
            endstream\n\
            endobj\n\
            startxref\n\
            14\n\
            %%EOF\n\0";
        let parser = parser_xref_test();
        assert!(parser.init_test_from_buffer(DATA));
        assert_eq!(parser.parser.start_parse_internal(), Ok(()));
        assert!(!parser.parser.xref_table_rebuilt());
        assert_objects_info(&parser.parser, &[]);
    }

    #[test]
    fn parser_xref_test_xref_has_invalid_width() {
        // The /W array needs to have at least 3 values.
        const DATA: &[u8] = b"%PDF1-7\n%\xa0\xf2\xa4\xf4\n\
            7 0 obj <<\n\
            \x20 /Filter /ASCIIHexDecode\n\
            \x20 /Root 1 0 R\n\
            \x20 /Size 3\n\
            \x20 /W [1 1]\n\
            >>\n\
            stream\n\
            02 FF 00\n\
            01 0F 00\n\
            01 12 00\n\
            endstream\n\
            endobj\n\
            startxref\n\
            14\n\
            %%EOF\n\0";
        let parser = parser_xref_test();
        assert!(parser.init_test_from_buffer(DATA));

        // StartParseInternal() succeeded not because XRef parsing succeeded, but
        // because RebuildCrossRef() got lucky with the data stream. Therefore, don't
        // bother checking the garbage output.
        assert_eq!(parser.parser.start_parse_internal(), Ok(()));
        assert!(parser.parser.xref_table_rebuilt());
    }

    #[test]
    fn parser_xref_test_xref_first_width_entry_is_zero() {
        // When the first /W array entry is 0, it implies the objects are all of the
        // normal type.
        const DATA: &[u8] = b"%PDF1-7\n%\xa0\xf2\xa4\xf4\n\
            7 0 obj <<\n\
            \x20 /Filter /ASCIIHexDecode\n\
            \x20 /Root 1 0 R\n\
            \x20 /Size 2\n\
            \x20 /W [0 1 1]\n\
            >>\n\
            stream\n\
            0F 00\n\
            12 00\n\
            endstream\n\
            endobj\n\
            startxref\n\
            14\n\
            %%EOF\n\0";
        let parser = parser_xref_test();
        assert!(parser.init_test_from_buffer(DATA));
        assert_eq!(parser.parser.start_parse_internal(), Ok(()));
        assert!(!parser.parser.xref_table_rebuilt());
        assert_objects_info(&parser.parser, &[(0, normal(15)), (1, normal(18))]);
    }

    #[test]
    fn parser_xref_test_xref_with_valid_index() {
        // The /Index specifies objects (2), (4, 5), (80, 81, 82).
        const DATA: &[u8] = b"%PDF1-7\n%\xa0\xf2\xa4\xf4\n\
            7 0 obj <<\n\
            \x20 /Filter /ASCIIHexDecode\n\
            \x20 /Root 1 0 R\n\
            \x20 /Size 83\n\
            \x20 /Index [2 1 4 2 80 3]\n\
            \x20 /W [1 1 1]\n\
            >>\n\
            stream\n\
            01 00 00\n\
            01 0F 00\n\
            01 12 00\n\
            01 20 00\n\
            01 22 00\n\
            01 25 00\n\
            endstream\n\
            endobj\n\
            startxref\n\
            14\n\
            %%EOF\n\0";
        let parser = parser_xref_test();
        assert!(parser.init_test_from_buffer(DATA));
        assert_eq!(parser.parser.start_parse_internal(), Ok(()));
        assert!(!parser.parser.xref_table_rebuilt());
        assert_objects_info(
            &parser.parser,
            &[
                (2, normal(0)),
                (4, normal(15)),
                (5, normal(18)),
                (80, normal(32)),
                (81, normal(34)),
                (82, normal(37)),
            ],
        );
    }

    #[test]
    fn parser_xref_test_xref_index_with_repeated_object() {
        // The /Index specifies objects (2, 3), (3). AKA the sub-sections overlap.
        const DATA: &[u8] = b"%PDF1-7\n%\xa0\xf2\xa4\xf4\n\
            7 0 obj <<\n\
            \x20 /Filter /ASCIIHexDecode\n\
            \x20 /Root 1 0 R\n\
            \x20 /Size 4\n\
            \x20 /Index [2 2 3 1]\n\
            \x20 /W [1 1 1]\n\
            >>\n\
            stream\n\
            01 00 00\n\
            01 0F 00\n\
            01 12 00\n\
            endstream\n\
            endobj\n\
            startxref\n\
            14\n\
            %%EOF\n\0";
        let parser = parser_xref_test();
        assert!(parser.init_test_from_buffer(DATA));
        assert_eq!(parser.parser.start_parse_internal(), Ok(()));
        assert!(!parser.parser.xref_table_rebuilt());
        // Since the /Index does not follow the spec, this is one of the 2
        // possible values that a parser can come up with.
        assert_objects_info(&parser.parser, &[(2, normal(0)), (3, normal(18))]);
    }

    #[test]
    fn parser_xref_test_xref_index_with_out_of_order_objects() {
        // The /Index specifies objects (3, 4), (2), which is not in ascending order.
        const DATA: &[u8] = b"%PDF1-7\n%\xa0\xf2\xa4\xf4\n\
            7 0 obj <<\n\
            \x20 /Filter /ASCIIHexDecode\n\
            \x20 /Root 1 0 R\n\
            \x20 /Size 5\n\
            \x20 /Index [3 2 2 1]\n\
            \x20 /W [1 1 1]\n\
            >>\n\
            stream\n\
            01 00 00\n\
            01 0F 00\n\
            01 12 00\n\
            endstream\n\
            endobj\n\
            startxref\n\
            14\n\
            %%EOF\n\0";
        let parser = parser_xref_test();
        assert!(parser.init_test_from_buffer(DATA));
        assert_eq!(parser.parser.start_parse_internal(), Ok(()));
        assert!(!parser.parser.xref_table_rebuilt());
        // Although the /Index does not follow the spec, the parser tolerates it.
        assert_objects_info(
            &parser.parser,
            &[(2, normal(18)), (3, normal(0)), (4, normal(15))],
        );
    }

    #[test]
    fn parser_xref_test_xref_with_index_and_wrong_size() {
        // The /Index specifies objects (2), (80, 81), so the /Size should be 82,
        // but is actually 81.
        const DATA: &[u8] = b"%PDF1-7\n%\xa0\xf2\xa4\xf4\n\
            7 0 obj <<\n\
            \x20 /Filter /ASCIIHexDecode\n\
            \x20 /Root 1 0 R\n\
            \x20 /Size 81\n\
            \x20 /Index [2 1 80 2]\n\
            \x20 /W [1 1 1]\n\
            >>\n\
            stream\n\
            01 00 00\n\
            01 0F 00\n\
            01 12 00\n\
            endstream\n\
            endobj\n\
            startxref\n\
            14\n\
            %%EOF\n\0";
        let parser = parser_xref_test();
        assert!(parser.init_test_from_buffer(DATA));
        assert_eq!(parser.parser.start_parse_internal(), Ok(()));
        assert!(!parser.parser.xref_table_rebuilt());
        assert_objects_info(
            &parser.parser,
            &[(2, normal(0)), (80, normal(15)), (81, normal(18))],
        );
    }
}

#[cfg(test)]
mod embedder_tests {
    // Ported from PDFium: core/fpdfapi/parser/cpdf_parser_embeddertest.cpp.
    // Where the test in PDFium loads a page or its text, the page's
    // dictionary and content are read here.

    use super::*;
    use crate::document::Document;
    use crate::test_support::{open_document, page_content, test_file_path};
    use fxcrt::stream::FileAccessStream;

    #[test]
    fn cpdf_parser_embedder_test_load_error_bug_454695() {
        // Test a dictionary with hex string instead of correct content.
        // Verify that the defective pdf shouldn't be opened correctly.
        assert_eq!(
            open_document("bug_454695.pdf").err(),
            Some(ParseError::Format)
        );
    }

    #[test]
    fn cpdf_parser_embedder_test_bug_481363() {
        // Test colorspace object with malformed dictionary.
        let doc = open_document("bug_481363.pdf").unwrap();
        assert!(doc.get_page_dictionary(0).is_some());
    }

    #[test]
    fn cpdf_parser_embedder_test_bug_544880() {
        // Test self referencing /Pages object.
        let doc = open_document("bug_544880.pdf").unwrap();
        // Shouldn't crash. We don't check the return value here because we get the
        // the count from the "/Count 1" in the testcase (at the time of writing)
        // rather than the actual count (0).
        let _ = doc.get_page_count();
        // Not in PDFium's test: going through the tree does not loop either.
        assert!(doc.get_page_dictionary(0).is_none());
    }

    #[test]
    fn cpdf_parser_embedder_test_bug_325a() {
        assert!(open_document("bug_325_a.pdf").is_err());
    }

    #[test]
    fn cpdf_parser_embedder_test_bug_325b() {
        assert!(open_document("bug_325_b.pdf").is_err());
    }

    #[test]
    fn cpdf_parser_embedder_test_bug_602650() {
        // Test the case that cross reference entries, which are well formed,
        // but do not match with the objects.
        let doc = open_document("bug_602650.pdf").unwrap();
        assert!(!doc.has_valid_cross_reference_table());
        // The page should not be blank.
        let content = page_content(&doc, 0).unwrap();
        assert!(!content.is_empty());
    }

    #[test]
    fn cpdf_parser_embedder_test_bug_757705() {
        assert!(open_document("bug_757705.pdf").is_ok());
    }

    #[test]
    fn cpdf_parser_embedder_test_load_main_cross_ref_table() {
        // `OpenDocumentLinearized`: PDFium opens the file through
        // `CPDF_DataAvail`, which loads the main cross reference table
        // before the second page is used.
        let file = FileAccessStream::create_from_filename(test_file_path(
            "feature_linearized_loading.pdf",
        ))
        .unwrap();
        let doc = Document::new(None, None);
        assert_eq!(
            doc.load_linearized_doc(ReadValidator::new(Rc::new(file)), &"".into()),
            Ok(())
        );
        let parser = doc.get_parser().unwrap();
        assert!(parser.get_linearized_header().is_some());
        assert_eq!(parser.load_linearized_main_xref_table(), Ok(()));
        // To check that main cross ref table is loaded correctly,will be enough to
        // check that the second page was correctly loaded. Because it is contains
        // crossrefs for second page.
        assert_eq!(doc.get_page_count(), 2);
        // The page should not be blank.
        let content = page_content(&doc, 1).unwrap();
        assert!(!content.is_empty());
    }

    #[test]
    fn cpdf_parser_embedder_test_bug_828049() {
        let doc = open_document("bug_828049.pdf").unwrap();
        assert!(doc.get_page_dictionary(0).is_some());
    }

    // crbug.com/1191313
    #[test]
    fn cpdf_parser_embedder_test_invalid_dictionary_keys() {
        assert!(open_document("bad_dict_keys.pdf").is_ok());
    }

    #[test]
    fn cpdf_parser_embedder_test_bug_457855936() {
        assert!(open_document("bug_457855936.pdf").is_err());
    }

    // Not in PDFium's tests: the parts of the parser's interface that the
    // tests above do not reach.
    #[test]
    fn what_the_parser_says_about_a_simple_file() {
        let doc = open_document("hello_world.pdf").unwrap();
        let parser = doc.get_parser().unwrap();
        assert_eq!(parser.get_file_version(), 17);
        assert!(!parser.is_xref_stream());
        assert!(!parser.xref_table_rebuilt());
        assert!(doc.has_valid_cross_reference_table());
        assert!(parser.get_last_xref_offset() > 0);
        assert_eq!(parser.get_root_obj_num(), 1);
        assert_eq!(parser.get_trailer_object_number(), 0);
        assert!(parser.get_encrypt_dict().is_none());
        assert!(parser.get_security_handler().is_none());
        assert_eq!(parser.get_permissions(false), 0xFFFF_FFFF);
        assert_eq!(parser.get_first_page_no(), 0);
        assert!(parser.is_valid_object_number(parser.get_last_obj_num()));
        assert!(!parser.is_valid_object_number(parser.get_last_obj_num() + 1));
        assert!(parser.is_object_free(0));
        assert!(!parser.is_object_free(1));
        assert!(parser.get_object_position_or_zero(1) > 0);
        let trailer = parser.get_combined_trailer().unwrap();
        assert!(!Rc::ptr_eq(&trailer, &parser.get_trailer().unwrap()));
        assert_eq!(
            trailer.get_integer_for("Size"),
            parser.get_last_obj_num() as i32 + 1
        );
        // One section: one end.
        let trailer_ends = parser.get_trailer_ends();
        assert_eq!(trailer_ends.len(), 1);
        assert!(i64::from(trailer_ends[0]) <= parser.get_document_size());
    }
}
