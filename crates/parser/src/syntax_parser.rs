// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_syntax_parser.cpp,
// cpdf_syntax_parser.h

//! Reading words and objects from a file.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use fxcrt::ByteString;
use fxcrt::extension::{
    fxsys_decimal_char_to_int, fxsys_hex_char_to_int, fxsys_is_hex_digit, fxsys_is_octal_digit,
};
use fxcrt::safe_types::{FileSize, FxSafeFileSize};
use fxcrt::stream::SeekableReadStream;
use fxcrt::system::fxsys_atoui;

use crate::array::Array;
use crate::dictionary::Dictionary;
use crate::indirect_object_holder::IndirectObjectHolder;
use crate::object::{Boolean, INVALID_OBJ_NUM, Name, Null, Number, Object, to_number};
use crate::read_validator::{ReadValidator, ScopedSession};
use crate::reference::Reference;
use crate::stream::{FILE_BUF_SIZE, Stream};
use crate::string::String as PdfString;
use crate::utility::{
    pdf_char_is_delimiter, pdf_char_is_line_ending, pdf_char_is_numeric, pdf_char_is_other,
    pdf_char_is_whitespace, pdf_name_decode,
};

/// `ReadStatus`
#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadStatus {
    Normal,
    Backslash,
    Octal,
    FinishOctal,
    CarriageReturn,
}

/// `EofState`: a state machine which goes % -> E -> O -> F -> line ending.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EofState {
    Initial,
    NonPercent,
    Percent,
    E,
    O,
    F,
    Invalid,
}

/// `CPDF_SyntaxParser::ParseType`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseType {
    Strict,
    Loose,
}

/// `CPDF_SyntaxParser::WordResult`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordResult {
    pub word: ByteString,
    pub is_number: bool,
}

/// `CPDF_SyntaxParser::WordType`
#[derive(Clone, Copy, PartialEq, Eq)]
enum WordType {
    Word,
    Number,
}

thread_local! {
    /// `CPDF_SyntaxParser::s_CurrentRecursionDepth`
    static CURRENT_RECURSION_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// `AutoRestorer<uint32_t> depth_restorer(&s_CurrentRecursionDepth)`
struct DepthRestorer(u32);

impl DepthRestorer {
    fn new() -> Self {
        DepthRestorer(CURRENT_RECURSION_DEPTH.get())
    }
}

impl Drop for DepthRestorer {
    fn drop(&mut self) {
        CURRENT_RECURSION_DEPTH.set(self.0);
    }
}

const WORD_BUFFER_SIZE: usize = 257;

/// `CPDF_SyntaxParser`: reads words and objects from a file, at a position
/// that it keeps.
///
/// Positions are relative to the start of the document, which is where the
/// `%PDF-` header is (`header_offset` into the file).
///
/// All methods take `&self`: reading a stream asks the holder for the
/// object its /Length refers to, and the holder comes back to the same
/// parser to read it.
pub struct SyntaxParser {
    file_access: Rc<ReadValidator>,
    /// The syntax parser use position relative to header offset. The header
    /// contains at file start, and can follow after some stuff. We ignore
    /// this stuff.
    header_offset: FileSize,
    file_len: FileSize,
    pos: Cell<FileSize>,
    file_buf: RefCell<Vec<u8>>,
    buf_offset: Cell<FileSize>,
    word_size: Cell<u32>,
    read_buffer_size: Cell<u32>,
    word_buffer: RefCell<[u8; WORD_BUFFER_SIZE]>,
    /// The syntax parser records traversed trailer end byte offsets here.
    trailer_ends: RefCell<Option<Rc<RefCell<Vec<u32>>>>>,
}

impl SyntaxParser {
    /// `CPDF_SyntaxParser::kParserMaxRecursionDepth`
    pub const PARSER_MAX_RECURSION_DEPTH: u32 = 64;

    /// `CPDF_SyntaxParser(RetainPtr<IFX_SeekableReadStream> file_access)`
    pub fn new(file_access: Rc<dyn SeekableReadStream>) -> Self {
        Self::with_validator(ReadValidator::new(file_access), 0)
    }

    /// `CPDF_SyntaxParser(RetainPtr<CPDF_ReadValidator> validator,
    /// FX_FILESIZE header_offset)`
    pub fn with_validator(validator: Rc<ReadValidator>, header_offset: FileSize) -> Self {
        let file_len = validator.get_size();
        debug_assert!(header_offset <= file_len);
        SyntaxParser {
            file_access: validator,
            header_offset,
            file_len,
            pos: Cell::new(0),
            file_buf: RefCell::new(Vec::new()),
            buf_offset: Cell::new(0),
            word_size: Cell::new(0),
            read_buffer_size: Cell::new(FILE_BUF_SIZE as u32),
            word_buffer: RefCell::new([0; WORD_BUFFER_SIZE]),
            trailer_ends: RefCell::new(None),
        }
    }

    /// `CPDF_SyntaxParser::SetReadBufferSize`
    pub fn set_read_buffer_size(&self, read_buffer_size: u32) {
        self.read_buffer_size.set(read_buffer_size);
    }

    /// `CPDF_SyntaxParser::GetPos`
    #[inline]
    pub fn get_pos(&self) -> FileSize {
        self.pos.get()
    }

    /// `CPDF_SyntaxParser::SetPos`
    pub fn set_pos(&self, pos: FileSize) {
        // PDFium has a `DCHECK_GE(pos, 0)` here. A negative position is
        // kept, as in a release build of PDFium, and every read at it fails.
        self.pos.set(pos.min(self.file_len));
    }

    /// `CPDF_SyntaxParser::SetTrailerEnds`: while a vector is set, the
    /// offsets of the ends of the `%%EOF` lines that are skipped are added
    /// to it.
    pub fn set_trailer_ends(&self, trailer_ends: Option<Rc<RefCell<Vec<u32>>>>) {
        *self.trailer_ends.borrow_mut() = trailer_ends;
    }

    /// `CPDF_SyntaxParser::GetCharAt`: the byte at `pos`. The position is
    /// left as it was.
    pub fn get_char_at(&self, pos: FileSize) -> Option<u8> {
        let saved_pos = self.pos.replace(pos);
        let ch = self.get_next_char();
        self.pos.set(saved_pos);
        ch
    }

    /// `CPDF_SyntaxParser::ReadBlockAt`
    fn read_block_at(&self, read_pos: FileSize) -> bool {
        if read_pos >= self.file_len {
            return false;
        }
        let mut read_size = self.read_buffer_size.get() as FileSize;
        match FxSafeFileSize::new(read_pos)
            .value()
            .and_then(|pos| pos.checked_add(read_size))
        {
            Some(end) if end <= self.file_len => {}
            _ => read_size = self.file_len.wrapping_sub(read_pos),
        }
        let mut file_buf = self.file_buf.borrow_mut();
        // A negative position gives a size that C++ wraps to a huge one, and
        // the read of it fails.
        let Ok(read_size) = usize::try_from(read_size) else {
            file_buf.clear();
            return false;
        };
        if read_pos < 0 {
            file_buf.clear();
            return false;
        }
        file_buf.resize(read_size, 0);
        if !self
            .file_access
            .read_block_at_offset(&mut file_buf, read_pos)
        {
            file_buf.clear();
            return false;
        }
        self.buf_offset.set(read_pos);
        true
    }

    /// `CPDF_SyntaxParser::GetNextChar`: the byte at the position, which
    /// moves on. `None` at the end of the file and when the read fails.
    pub fn get_next_char(&self) -> Option<u8> {
        let pos = self.pos.get().wrapping_add(self.header_offset);
        if pos >= self.file_len {
            return None;
        }

        if !self.is_position_read(pos) && !self.read_block_at(pos) {
            return None;
        }

        let ch = *self
            .file_buf
            .borrow()
            .get(usize::try_from(pos - self.buf_offset.get()).ok()?)?;
        self.pos.set(self.pos.get() + 1);
        Some(ch)
    }

    /// `CPDF_SyntaxParser::GetDocumentSize`: the size of the file from the
    /// header on. All offsets read from the document should not be greater
    /// than it.
    pub fn get_document_size(&self) -> FileSize {
        self.file_len - self.header_offset
    }

    /// `CPDF_SyntaxParser::GetCharAtBackward`
    fn get_char_at_backward(&self, pos: FileSize) -> Option<u8> {
        let pos = pos.wrapping_add(self.header_offset);
        if pos >= self.file_len {
            return None;
        }

        if !self.is_position_read(pos) {
            let mut block_start = 0;
            if pos >= FILE_BUF_SIZE as FileSize {
                block_start = pos - FILE_BUF_SIZE as FileSize + 1;
            }
            if !self.read_block_at(block_start) || !self.is_position_read(pos) {
                return None;
            }
        }
        self.file_buf
            .borrow()
            .get(usize::try_from(pos - self.buf_offset.get()).ok()?)
            .copied()
    }

    /// `CPDF_SyntaxParser::ReadBlock`: fills `buffer` from the position,
    /// which moves past what was read.
    pub fn read_block(&self, buffer: &mut [u8]) -> bool {
        if !self
            .file_access
            .read_block_at_offset(buffer, self.pos.get().wrapping_add(self.header_offset))
        {
            return false;
        }
        self.pos.set(self.pos.get() + buffer.len() as FileSize);
        true
    }

    /// Adds a byte to the word, if there is room for it.
    fn push_word_char(&self, ch: u8) {
        let word_size = self.word_size.get() as usize;
        if word_size < WORD_BUFFER_SIZE - 1 {
            self.word_buffer.borrow_mut()[word_size] = ch;
            self.word_size.set(word_size as u32 + 1);
        }
    }

    /// `CPDF_SyntaxParser::GetNextWordInternal`
    fn get_next_word_internal(&self) -> WordType {
        self.word_size.set(0);
        let mut word_type = WordType::Number;

        self.to_next_word();
        let Some(mut ch) = self.get_next_char() else {
            return word_type;
        };

        if pdf_char_is_delimiter(ch) {
            word_type = WordType::Word;

            self.push_word_char(ch);
            if ch == b'/' {
                loop {
                    let Some(next) = self.get_next_char() else {
                        return word_type;
                    };
                    ch = next;

                    if !pdf_char_is_other(ch) && !pdf_char_is_numeric(ch) {
                        self.pos.set(self.pos.get() - 1);
                        return word_type;
                    }

                    self.push_word_char(ch);
                }
            } else if ch == b'<' {
                let Some(next) = self.get_next_char() else {
                    return word_type;
                };

                if next == b'<' {
                    self.push_word_char(next);
                } else {
                    self.pos.set(self.pos.get() - 1);
                }
            } else if ch == b'>' {
                let Some(next) = self.get_next_char() else {
                    return word_type;
                };

                if next == b'>' {
                    self.push_word_char(next);
                } else {
                    self.pos.set(self.pos.get() - 1);
                }
            }
            return word_type;
        }

        loop {
            self.push_word_char(ch);

            if !pdf_char_is_numeric(ch) {
                word_type = WordType::Word;
            }

            let Some(next) = self.get_next_char() else {
                return word_type;
            };
            ch = next;

            if pdf_char_is_delimiter(ch) || pdf_char_is_whitespace(ch) {
                self.pos.set(self.pos.get() - 1);
                break;
            }
        }
        word_type
    }

    /// `CPDF_SyntaxParser::ReadString`: the literal string whose opening
    /// parenthesis has just been read.
    pub fn read_string(&self) -> ByteString {
        let Some(mut ch) = self.get_next_char() else {
            return ByteString::new();
        };

        let mut buf: Vec<u8> = Vec::new();
        let mut parlevel: i32 = 0;
        let mut status = ReadStatus::Normal;
        let mut esc_code: i32 = 0;
        loop {
            // Whether `ch` is looked at again in the new state: `continue`
            // in the C++.
            let mut again = false;
            match status {
                ReadStatus::Normal => {
                    if ch == b')' {
                        if parlevel == 0 {
                            return ByteString::from(buf);
                        }
                        parlevel -= 1;
                    } else if ch == b'(' {
                        parlevel += 1;
                    }
                    if ch == b'\\' {
                        status = ReadStatus::Backslash;
                    } else {
                        buf.push(ch);
                    }
                }
                ReadStatus::Backslash => {
                    if fxsys_is_octal_digit(ch) {
                        esc_code = fxsys_decimal_char_to_int(ch);
                        status = ReadStatus::Octal;
                    } else if ch == b'\r' {
                        status = ReadStatus::CarriageReturn;
                    } else {
                        match ch {
                            b'n' => buf.push(b'\n'),
                            b'r' => buf.push(b'\r'),
                            b't' => buf.push(b'\t'),
                            b'b' => buf.push(0x08),
                            b'f' => buf.push(0x0c),
                            b'\n' => {}
                            _ => buf.push(ch),
                        }
                        status = ReadStatus::Normal;
                    }
                }
                ReadStatus::Octal => {
                    if fxsys_is_octal_digit(ch) {
                        esc_code = esc_code * 8 + fxsys_decimal_char_to_int(ch);
                        status = ReadStatus::FinishOctal;
                    } else {
                        // Truncation as in `static_cast<char>`.
                        buf.push(esc_code as u8);
                        status = ReadStatus::Normal;
                        again = true;
                    }
                }
                ReadStatus::FinishOctal => {
                    status = ReadStatus::Normal;
                    if fxsys_is_octal_digit(ch) {
                        esc_code = esc_code * 8 + fxsys_decimal_char_to_int(ch);
                        buf.push(esc_code as u8);
                    } else {
                        buf.push(esc_code as u8);
                        again = true;
                    }
                }
                ReadStatus::CarriageReturn => {
                    status = ReadStatus::Normal;
                    if ch != b'\n' {
                        again = true;
                    }
                }
            }
            if again {
                continue;
            }

            match self.get_next_char() {
                Some(next) => ch = next,
                None => break,
            }
        }

        self.get_next_char();
        ByteString::from(buf)
    }

    /// `CPDF_SyntaxParser::ReadHexString`: the hexadecimal string whose
    /// opening angle bracket has just been read.
    pub fn read_hex_string(&self) -> Vec<u8> {
        let Some(mut ch) = self.get_next_char() else {
            return Vec::new();
        };

        let mut buf: Vec<u8> = Vec::new();
        let mut first = true;
        let mut code: u8 = 0;
        loop {
            if ch == b'>' {
                break;
            }

            if fxsys_is_hex_digit(ch) {
                let val = fxsys_hex_char_to_int(ch) as u8;
                if first {
                    code = val * 16;
                } else {
                    code += val;
                    buf.push(code);
                }
                first = !first;
            }

            match self.get_next_char() {
                Some(next) => ch = next,
                None => break,
            }
        }
        if !first {
            buf.push(code);
        }

        buf
    }

    /// `CPDF_SyntaxParser::ToNextLine`: moves the position past the next
    /// end of line.
    pub fn to_next_line(&self) {
        while let Some(ch) = self.get_next_char() {
            if ch == b'\n' {
                break;
            }

            if ch == b'\r' {
                // At the end of the file `ch` stays `\r` in the C++, and the
                // position moves back as well.
                if self.get_next_char() != Some(b'\n') {
                    self.pos.set(self.pos.get() - 1);
                }
                break;
            }
        }
    }

    /// `CPDF_SyntaxParser::ToNextWord`: moves the position past whitespace
    /// and comments.
    pub fn to_next_word(&self) {
        if self.trailer_ends.borrow().is_some() {
            self.recording_to_next_word();
            return;
        }

        let Some(mut ch) = self.get_next_char() else {
            return;
        };

        loop {
            while pdf_char_is_whitespace(ch) {
                match self.get_next_char() {
                    Some(next) => ch = next,
                    None => return,
                }
            }

            if ch != b'%' {
                break;
            }

            loop {
                match self.get_next_char() {
                    Some(next) => ch = next,
                    None => return,
                }
                if pdf_char_is_line_ending(ch) {
                    break;
                }
            }
        }
        self.pos.set(self.pos.get() - 1);
    }

    /// `CPDF_SyntaxParser::RecordingToNextWord`: as
    /// [`to_next_word`](Self::to_next_word), and records where the `%%EOF`
    /// lines that are skipped end.
    pub fn recording_to_next_word(&self) {
        let Some(trailer_ends) = self.trailer_ends.borrow().clone() else {
            debug_assert!(false);
            return;
        };

        let mut eof_state = EofState::Initial;
        // Find the first character which is neither whitespace, nor part of
        // a comment.
        loop {
            let Some(mut ch) = self.get_next_char() else {
                return;
            };
            match eof_state {
                EofState::Initial => {
                    if !pdf_char_is_whitespace(ch) {
                        eof_state = if ch == b'%' {
                            EofState::Percent
                        } else {
                            EofState::NonPercent
                        };
                    }
                }
                EofState::NonPercent => {}
                EofState::Percent => {
                    if ch == b'E' {
                        eof_state = EofState::E;
                    } else if ch != b'%' {
                        eof_state = EofState::Invalid;
                    }
                }
                EofState::E => {
                    eof_state = if ch == b'O' {
                        EofState::O
                    } else {
                        EofState::Invalid
                    };
                }
                EofState::O => {
                    eof_state = if ch == b'F' {
                        EofState::F
                    } else {
                        EofState::Invalid
                    };
                }
                EofState::F => {
                    if ch == b'\r' {
                        // See if \r has to be combined with a \n that
                        // follows it immediately.
                        match self.get_next_char() {
                            Some(b'\n') => ch = b'\n',
                            Some(_) => {
                                ch = b'\r';
                                self.pos.set(self.pos.get() - 1);
                            }
                            None => {}
                        }
                    }

                    // If we now have a \r, that's not followed by a \n, so
                    // both are OK.
                    if ch == b'\r' || ch == b'\n' {
                        // Truncation as in C++, where the vector holds
                        // `unsigned int`.
                        trailer_ends.borrow_mut().push(self.pos.get() as u32);
                    }
                    eof_state = EofState::Invalid;
                }
                EofState::Invalid => {}
            }
            if pdf_char_is_line_ending(ch) {
                eof_state = EofState::Initial;
            }
            if eof_state == EofState::NonPercent {
                break;
            }
        }
        self.pos.set(self.pos.get() - 1);
    }

    /// The word that was read last, as it is in the word buffer.
    fn word_buffer_word(&self) -> ByteString {
        let word_buffer = self.word_buffer.borrow();
        ByteString::from(&word_buffer[..self.word_size.get() as usize])
    }

    /// `CPDF_SyntaxParser::GetNextWord`: the next word, and whether it is
    /// made of the characters of a number only. An empty word at the end of
    /// the file and when a read fails.
    pub fn get_next_word(&self) -> WordResult {
        let _read_session = ScopedSession::new(self.get_validator());
        let word_type = self.get_next_word_internal();
        let word = if self.file_access.has_read_problems() {
            ByteString::new()
        } else {
            self.word_buffer_word()
        };
        WordResult {
            word,
            is_number: word_type == WordType::Number,
        }
    }

    /// `CPDF_SyntaxParser::PeekNextWord`: the next word. The position is
    /// left as it was.
    pub fn peek_next_word(&self) -> ByteString {
        let saved_pos = self.pos.get();
        let word = self.get_next_word().word;
        self.pos.set(saved_pos);
        word
    }

    /// `CPDF_SyntaxParser::GetKeyword`
    pub fn get_keyword(&self) -> ByteString {
        self.get_next_word().word
    }

    /// `CPDF_SyntaxParser::GetObjectBody`: the object at the position.
    /// References in it refer to `obj_list`.
    pub fn get_object_body(&self, obj_list: Option<&Rc<IndirectObjectHolder>>) -> Option<Object> {
        let _read_session = ScopedSession::new(self.get_validator());
        let result = self.get_object_body_internal(obj_list, ParseType::Loose);
        if self.file_access.has_read_problems() {
            return None;
        }
        result
    }

    /// `CPDF_SyntaxParser::GetObjectBodyInternal`
    fn get_object_body_internal(
        &self,
        obj_list: Option<&Rc<IndirectObjectHolder>>,
        parse_type: ParseType,
    ) -> Option<Object> {
        let _depth_restorer = DepthRestorer::new();
        let depth = CURRENT_RECURSION_DEPTH.get() + 1;
        CURRENT_RECURSION_DEPTH.set(depth);
        if depth > Self::PARSER_MAX_RECURSION_DEPTH {
            return None;
        }

        let saved_obj_pos = self.pos.get();
        let word_result = self.get_next_word();
        let word = &word_result.word;
        if word.is_empty() {
            return None;
        }

        if word_result.is_number {
            let saved_pos = self.pos.get();
            let nextword = self.get_next_word();
            if !nextword.is_number {
                self.pos.set(saved_pos);
                return Some(Number::from_string(word.as_bytes()).into());
            }

            let nextword2 = self.get_next_word();
            if nextword2.word != "R" {
                self.pos.set(saved_pos);
                return Some(Number::from_string(word.as_bytes()).into());
            }

            let refnum = fxsys_atoui(word.as_bytes());
            if refnum == INVALID_OBJ_NUM {
                return None;
            }

            return Some(Reference::new(obj_list, refnum).into());
        }

        if *word == "true" || *word == "false" {
            return Some(Boolean::new(*word == "true").into());
        }

        if *word == "null" {
            return Some(Null::new().into());
        }

        if *word == "(" {
            return Some(PdfString::new(self.read_string()).into());
        }

        if *word == "<" {
            return Some(PdfString::from_hex_data(&self.read_hex_string()).into());
        }

        if *word == "[" {
            let array = Array::new();
            while let Some(obj) = self.get_object_body_internal(obj_list, ParseType::Loose) {
                // `obj` cannot be a stream, per ISO 32000-1:2008 section
                // 7.3.8.1.
                if !obj.is_stream() {
                    array.append(obj);
                }
            }
            return if parse_type == ParseType::Loose || self.word_buffer.borrow()[0] == b']' {
                Some(array.into())
            } else {
                None
            };
        }

        if word.front() == b'/' {
            let name = self.word_buffer_word();
            return Some(
                Name::new(pdf_name_decode(name.as_bytes().get(1..).unwrap_or(&[]))).into(),
            );
        }

        if *word == "<<" {
            let dict = Dictionary::new();
            loop {
                let inner_word_result = self.get_next_word();
                let inner_word = &inner_word_result.word;
                if inner_word.is_empty() {
                    return None;
                }

                let saved_pos = self.pos.get() - inner_word.get_length() as FileSize;
                if *inner_word == ">>" {
                    break;
                }

                if *inner_word == "endobj" {
                    self.pos.set(saved_pos);
                    break;
                }

                if inner_word.front() != b'/' {
                    continue;
                }

                let key = pdf_name_decode(inner_word.as_bytes());
                if key.is_empty() && parse_type == ParseType::Loose {
                    continue;
                }

                let Some(obj) = self.get_object_body_internal(obj_list, ParseType::Loose) else {
                    if parse_type == ParseType::Loose {
                        continue;
                    }

                    self.to_next_line();
                    return None;
                };

                // `key` has to be "/X" at the minimum.
                // `obj` cannot be a stream, per ISO 32000-1:2008 section
                // 7.3.8.1.
                if key.get_length() > 1 && !obj.is_stream() {
                    dict.set_for(&key.as_bytes()[1..], obj);
                }
            }

            let saved_pos = self.pos.get();
            if self.get_next_word().word != "stream" {
                self.pos.set(saved_pos);
                return Some(dict.into());
            }
            return self.read_stream(dict).map(Object::from);
        }

        if *word == ">>" {
            self.pos.set(saved_obj_pos);
        }

        None
    }

    /// `CPDF_SyntaxParser::GetIndirectObject`: the object at the position,
    /// which is where its `N G obj` is. The object has its numbers set.
    pub fn get_indirect_object(
        &self,
        obj_list: Option<&Rc<IndirectObjectHolder>>,
        parse_type: ParseType,
    ) -> Option<Object> {
        let _read_session = ScopedSession::new(self.get_validator());
        let saved_pos = self.get_pos();

        let objnum_word_result = self.get_next_word();
        if !objnum_word_result.is_number || objnum_word_result.word.is_empty() {
            self.set_pos(saved_pos);
            return None;
        }
        let parser_objnum = fxsys_atoui(objnum_word_result.word.as_bytes());

        let gennum_word_result = self.get_next_word();
        let gennum_word = &gennum_word_result.word;
        if !gennum_word_result.is_number || gennum_word.is_empty() {
            self.set_pos(saved_pos);
            return None;
        }
        let parser_gennum = fxsys_atoui(gennum_word.as_bytes());

        if self.get_keyword() != "obj" {
            self.set_pos(saved_pos);
            return None;
        }

        let obj = self.get_object_body_internal(obj_list, parse_type);
        if let Some(obj) = &obj {
            obj.set_obj_num(parser_objnum);
            obj.set_gen_num(parser_gennum);
        }

        if self.file_access.has_read_problems() {
            None
        } else {
            obj
        }
    }

    /// `CPDF_SyntaxParser::ReadEOLMarkers`
    fn read_eol_markers(&self, pos: FileSize) -> u32 {
        let byte1 = self.get_char_at(pos).unwrap_or(0);
        let byte2 = self.get_char_at(pos.wrapping_add(1)).unwrap_or(0);
        if byte1 == b'\r' && byte2 == b'\n' {
            return 2;
        }

        if byte1 == b'\r' || byte1 == b'\n' {
            return 1;
        }

        0
    }

    /// `CPDF_SyntaxParser::FindWordPos`
    fn find_word_pos(&self, word: &[u8]) -> FileSize {
        let saved_pos = self.pos.get();
        let word_len = word.len() as FileSize;
        let mut end_offset = self.find_tag(word);
        let mut result = -1;
        while end_offset >= 0 {
            // Stop searching when word is found.
            if self.is_whole_word(self.get_pos() - word_len, self.file_len, word, true) {
                result = self.get_pos() - word_len;
                break;
            }
            end_offset = self.find_tag(word);
        }
        self.pos.set(saved_pos);
        result
    }

    /// `CPDF_SyntaxParser::FindStreamEndPos`
    fn find_stream_end_pos(&self) -> FileSize {
        let mut end_stream_word_offset = self.find_word_pos(b"endstream");
        let end_obj_word_offset = self.find_word_pos(b"endobj");

        // Can't find "endstream" or "endobj".
        if end_stream_word_offset < 0 && end_obj_word_offset < 0 {
            return -1;
        }

        if end_stream_word_offset < 0 && end_obj_word_offset >= 0 {
            // Correct the position of end stream.
            end_stream_word_offset = end_obj_word_offset;
        } else if end_stream_word_offset >= 0 && end_obj_word_offset < 0 {
            // Correct the position of end obj: nothing reads it afterwards.
        } else if end_stream_word_offset > end_obj_word_offset {
            end_stream_word_offset = end_obj_word_offset;
        }

        let mut num_markers = self.read_eol_markers(end_stream_word_offset - 2);
        if num_markers == 2 {
            end_stream_word_offset -= 2;
        } else {
            num_markers = self.read_eol_markers(end_stream_word_offset - 1);
            if num_markers == 1 {
                end_stream_word_offset -= 1;
            }
        }
        if end_stream_word_offset < self.get_pos() {
            return -1;
        }
        end_stream_word_offset
    }

    /// Whether the word buffer starts with `keyword`: the `memcmp` of
    /// `ReadStream`.
    fn word_buffer_starts_with(&self, keyword: &[u8]) -> bool {
        self.word_buffer.borrow().starts_with(keyword)
    }

    /// Reads `len` bytes of the file from `offset`: what the C++ does by
    /// making a `ReadableSubStream` and reading all of it.
    fn read_sub_stream(&self, offset: FileSize, len: FileSize) -> Option<Vec<u8>> {
        let mut data = vec![0u8; usize::try_from(len).ok()?];
        if !self.file_access.read_block_at_offset(&mut data, offset) {
            return None;
        }
        Some(data)
    }

    /// `CPDF_SyntaxParser::ReadStream`: the stream whose dictionary and
    /// `stream` keyword have just been read. The data is copied.
    fn read_stream(&self, dict: Rc<Dictionary>) -> Option<Rc<Stream>> {
        // This may parse another object with this parser.
        let len_obj = to_number(dict.get_direct_object_for("Length"));
        let mut len: FileSize = len_obj.map_or(-1, |len_obj| len_obj.get_integer() as FileSize);

        // Locate the start of stream.
        self.to_next_line();
        let stream_start_pos = self.get_pos();

        if len > 0 {
            match self.get_pos().checked_add(len) {
                Some(pos) if pos < self.file_len => {}
                _ => len = -1,
            }
        }

        // Where the data is in the file, and how long: `substream`.
        let mut substream: Option<(FileSize, FileSize)> = None;
        if len > 0 {
            // Check data availability first to allow the Validator to
            // request data smoothly, without jumps.
            if !self
                .file_access
                .check_data_range_and_request_if_unavailable(
                    self.header_offset + self.get_pos(),
                    len as usize,
                )
            {
                return None;
            }

            substream = Some((self.header_offset + self.get_pos(), len));
            self.set_pos(self.get_pos() + len);
        }

        const END_STREAM_STR: &[u8] = b"endstream";
        const END_OBJ_STR: &[u8] = b"endobj";

        // Note, we allow zero length streams as we need to pass them through
        // when we are importing pages into a new document.
        if len >= 0 {
            let _read_session = ScopedSession::new(self.get_validator());
            self.pos
                .set(self.pos.get() + self.read_eol_markers(self.get_pos()) as FileSize);
            let zap_length = END_STREAM_STR.len() + 1;
            self.word_buffer.borrow_mut()[..zap_length].fill(0);
            self.get_next_word_internal();
            if self.file_access.has_read_problems() {
                return None;
            }

            // Earlier version of PDF specification doesn't require EOL
            // marker before 'endstream' keyword. If keyword 'endstream'
            // follows the bytes in specified length, it signals the end of
            // stream.
            if !self.word_buffer_starts_with(END_STREAM_STR) {
                substream = None;
                len = -1;
                self.set_pos(stream_start_pos);
            }
        }

        if len < 0 {
            // If len is not available or incorrect, len needs to be
            // calculated by searching the keywords "endstream" or "endobj".
            let stream_end_pos = self.find_stream_end_pos();
            if stream_end_pos < 0 {
                return None;
            }

            len = stream_end_pos - stream_start_pos;
            debug_assert!(len >= 0);
            if len > 0 {
                self.set_pos(stream_start_pos);

                // Check data availability first to allow the Validator to
                // request data smoothly, without jumps.
                if !self
                    .file_access
                    .check_data_range_and_request_if_unavailable(
                        self.header_offset + self.get_pos(),
                        len as usize,
                    )
                {
                    return None;
                }

                substream = Some((self.header_offset + self.get_pos(), len));
                self.set_pos(self.get_pos() + len);
            }
        }

        let stream = match substream {
            Some((offset, len)) => {
                // It is unclear from CPDF_SyntaxParser's perspective what
                // object `substream` is ultimately holding references to. To
                // avoid unexpectedly changing object lifetimes by handing
                // `substream` to `stream`, make a copy of the data here.
                let data = self.read_sub_stream(offset, len)?;
                Stream::from_data(data, dict)
            }
            None => {
                debug_assert!(len == 0);
                Stream::new(dict)
            }
        };
        let end_stream_offset = self.get_pos();
        let zap_length = END_OBJ_STR.len() + 1;
        self.word_buffer.borrow_mut()[..zap_length].fill(0);
        self.get_next_word_internal();

        // Allow whitespace after endstream and before a newline.
        while let Some(ch) = self.get_next_char() {
            if !pdf_char_is_whitespace(ch) || pdf_char_is_line_ending(ch) {
                break;
            }
        }
        self.set_pos((self.get_pos() - 1).max(0));

        let num_markers = self.read_eol_markers(self.get_pos());
        if self.word_size.get() as usize == END_OBJ_STR.len()
            && num_markers != 0
            && self.word_buffer_starts_with(END_OBJ_STR)
        {
            self.set_pos(end_stream_offset);
        }
        Some(stream)
    }

    /// `CPDF_SyntaxParser::GetDirectNum`: the next word as an unsigned
    /// number, 0 if it is not one.
    pub fn get_direct_num(&self) -> u32 {
        if self.get_next_word_internal() != WordType::Number {
            return 0;
        }

        let word_buffer = self.word_buffer.borrow();
        fxsys_atoui(&word_buffer[..self.word_size.get() as usize])
    }

    /// `CPDF_SyntaxParser::GetValidator`
    pub fn get_validator(&self) -> Rc<ReadValidator> {
        Rc::clone(&self.file_access)
    }

    /// `CPDF_SyntaxParser::IsWholeWord`
    fn is_whole_word(
        &self,
        startpos: FileSize,
        limit: FileSize,
        tag: &[u8],
        check_keyword: bool,
    ) -> bool {
        let (Some(&first), Some(&last)) = (tag.first(), tag.last()) else {
            return true;
        };
        let taglen = tag.len() as FileSize;

        let check_left = !pdf_char_is_delimiter(first) && !pdf_char_is_whitespace(first);
        let check_right = !pdf_char_is_delimiter(last) && !pdf_char_is_whitespace(last);

        if check_right
            && startpos + taglen <= limit
            && let Some(ch) = self.get_char_at(startpos + taglen)
            && (pdf_char_is_numeric(ch)
                || pdf_char_is_other(ch)
                || (check_keyword && pdf_char_is_delimiter(ch)))
        {
            return false;
        }

        if check_left
            && startpos > 0
            && let Some(ch) = self.get_char_at(startpos - 1)
            && (pdf_char_is_numeric(ch)
                || pdf_char_is_other(ch)
                || (check_keyword && pdf_char_is_delimiter(ch)))
        {
            return false;
        }
        true
    }

    /// `CPDF_SyntaxParser::BackwardsSearchToWord`: searches for `word` as a
    /// whole word, backwards from the position and at most `limit` bytes
    /// back (0 for no limit). If it is found, the position is where it
    /// starts.
    pub fn backwards_search_to_word(&self, word: &[u8], limit: FileSize) -> bool {
        let taglen = word.len() as i32;
        if taglen == 0 {
            return false;
        }

        let mut pos = self.pos.get();
        let mut offset = taglen - 1;
        loop {
            if limit != 0 && pos <= self.pos.get() - limit {
                return false;
            }

            let Some(byte) = self.get_char_at_backward(pos) else {
                return false;
            };
            // An `offset` of -1 can only be reached with a word of one
            // byte, where the C++ reads out of the word.
            if usize::try_from(offset)
                .ok()
                .and_then(|offset| word.get(offset))
                == Some(&byte)
            {
                offset -= 1;
                if offset >= 0 {
                    pos -= 1;
                    continue;
                }
                if self.is_whole_word(pos, limit, word, false) {
                    self.pos.set(pos);
                    return true;
                }
            }
            offset = if byte == word[word.len() - 1] {
                taglen - 2
            } else {
                taglen - 1
            };
            pos -= 1;
            if pos < 0 {
                return false;
            }
        }
    }

    /// `CPDF_SyntaxParser::FindTag`: searches for `tag` forwards from the
    /// position, and returns how far from the position it starts, or -1.
    /// If it is found, the position is after it.
    pub fn find_tag(&self, tag: &[u8]) -> FileSize {
        let startpos = self.get_pos();
        debug_assert!(!tag.is_empty());

        loop {
            let match_start_pos = self.get_pos();
            let mut match_found = true;
            for &expected in tag {
                let Some(ch) = self.get_next_char() else {
                    return -1;
                };
                if ch != expected {
                    match_found = false;
                    break;
                }
            }

            if match_found {
                return match_start_pos - startpos;
            }

            // On running into a mismatch, the code restarts from one place
            // ahead w.r.t. the previous iteration.
            self.set_pos(match_start_pos + 1);
        }
    }

    /// `CPDF_SyntaxParser::IsPositionRead`
    fn is_position_read(&self, pos: FileSize) -> bool {
        let buf_offset = self.buf_offset.get();
        buf_offset <= pos && pos < buf_offset + self.file_buf.borrow().len() as FileSize
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/parser/cpdf_syntax_parser_unittest.cpp

    use fxcrt::stream::ReadOnlySpanStream;

    use super::*;

    /// `FailAfterFirstReadStream`
    struct FailAfterFirstReadStream {
        stream: ReadOnlySpanStream,
        did_read: Cell<bool>,
    }

    impl SeekableReadStream for FailAfterFirstReadStream {
        fn get_size(&self) -> FileSize {
            self.stream.get_size()
        }

        fn read_block_at_offset(&self, buffer: &mut [u8], offset: FileSize) -> bool {
            if self.did_read.get() {
                return false;
            }
            self.did_read.set(true);
            self.stream.read_block_at_offset(buffer, offset)
        }
    }

    fn parser(data: &'static [u8]) -> SyntaxParser {
        SyntaxParser::new(Rc::new(ReadOnlySpanStream::new(data)))
    }

    #[test]
    fn syntax_parser_test_read_hex_string() {
        {
            // Empty string.
            let parser = parser(b"");
            assert!(parser.read_hex_string().is_empty());
            assert_eq!(parser.get_pos(), 0);
        }
        {
            // Blank string.
            let parser = parser(b"  ");
            assert!(parser.read_hex_string().is_empty());
            assert_eq!(parser.get_pos(), 2);
        }
        {
            // Skips unknown characters.
            let parser = parser(b"z12b");
            assert_eq!(parser.read_hex_string(), [0x12, 0xb0]);
            assert_eq!(parser.get_pos(), 4);
        }
        {
            // Skips unknown characters.
            let parser = parser(b"*<&*#$^&@1");
            assert_eq!(parser.read_hex_string(), [0x10]);
            assert_eq!(parser.get_pos(), 10);
        }
        {
            // Skips unknown characters.
            let parser = parser(b"\x80zab");
            assert_eq!(parser.read_hex_string(), [0xab]);
            assert_eq!(parser.get_pos(), 4);
        }
        {
            // Skips unknown characters.
            let parser = parser(b"\xffzab");
            assert_eq!(parser.read_hex_string(), [0xab]);
            assert_eq!(parser.get_pos(), 4);
        }
        {
            // Regular conversion.
            let parser = parser(b"1A2b>abcd");
            assert_eq!(parser.read_hex_string(), [0x1a, 0x2b]);
            assert_eq!(parser.get_pos(), 5);
        }
        {
            // Position out of bounds.
            let parser = parser(b"12ab>");
            parser.set_pos(5);
            assert!(parser.read_hex_string().is_empty());

            parser.set_pos(6);
            assert!(parser.read_hex_string().is_empty());

            parser.set_pos(FileSize::MAX);
            assert!(parser.read_hex_string().is_empty());

            // Check string still parses when set to 0.
            parser.set_pos(0);
            assert_eq!(parser.read_hex_string(), [0x12, 0xab]);
        }
        {
            // Missing ending >.
            let parser = parser(b"1A2b");
            assert_eq!(parser.read_hex_string(), [0x1a, 0x2b]);
            assert_eq!(parser.get_pos(), 4);
        }
        {
            // Missing ending >.
            let parser = parser(b"12abz");
            assert_eq!(parser.read_hex_string(), [0x12, 0xab]);
            assert_eq!(parser.get_pos(), 5);
        }
        {
            // Uneven number of bytes.
            let parser = parser(b"1A2>asdf");
            assert_eq!(parser.read_hex_string(), [0x1a, 0x20]);
            assert_eq!(parser.get_pos(), 4);
        }
        {
            // Uneven number of bytes.
            let parser = parser(b"1A2zasdf");
            assert_eq!(parser.read_hex_string(), [0x1a, 0x2a, 0xdf]);
            assert_eq!(parser.get_pos(), 8);
        }
        {
            // Just ending character.
            let parser = parser(b">");
            assert!(parser.read_hex_string().is_empty());
            assert_eq!(parser.get_pos(), 1);
        }
    }

    #[test]
    fn syntax_parser_test_get_invalid_reference() {
        // Data with a reference with number CPDF_Object::kInvalidObjNum
        let parser = parser(b"4294967295 0 R");
        let reference = parser.get_object_body(None);
        assert!(reference.is_none());
    }

    #[test]
    fn syntax_parser_test_peek_next_word() {
        let parser = parser(b"    WORD \0");
        assert_eq!(parser.peek_next_word(), "WORD");
        assert_eq!(parser.get_next_word().word, "WORD");
    }

    #[test]
    fn syntax_parser_test_read_stream_error() {
        const DATA: &[u8] = b"1 0 obj\n<</Length 4>>stream\ntest\nendstream\nendobj";
        let parser = SyntaxParser::new(Rc::new(FailAfterFirstReadStream {
            stream: ReadOnlySpanStream::new(DATA),
            did_read: Cell::new(false),
        }));
        assert!(parser.get_indirect_object(None, ParseType::Loose).is_none());
    }

    /// Not in PDFium's tests: the objects the parser makes.
    #[test]
    fn get_object_body_of_each_type() {
        let parser = parser(
            b"<< /Type /Page /N 12 /F -1.5 /S (a\\(b\\)\\101\\n) /H <4142> \
              /A [1 2 0 R true false null] /D << /K /V#20 >> >> 7",
        );
        let obj = parser.get_object_body(None).unwrap();
        let dict = obj.as_dictionary().unwrap();
        assert_eq!(dict.get_name_for("Type"), "Page");
        assert_eq!(dict.get_integer_for("N"), 12);
        assert_eq!(dict.get_float_for("F"), -1.5);
        assert_eq!(dict.get_byte_string_for("S"), "a(b)A\n");
        assert_eq!(dict.get_byte_string_for("H"), "AB");
        assert!(dict.get_string_for("H").unwrap().is_hex());
        let array = dict.get_array_for("A").unwrap();
        assert_eq!(array.size(), 5);
        assert_eq!(array.get_integer_at(0), 1);
        assert_eq!(
            array
                .get_object_at(1)
                .unwrap()
                .as_reference()
                .unwrap()
                .get_ref_obj_num(),
            2
        );
        assert!(array.get_boolean_at(2, false));
        assert!(!array.get_boolean_at(3, true));
        assert!(array.get_object_at(4).unwrap().is_null());
        assert_eq!(dict.get_dict_for("D").unwrap().get_name_for("K"), "V ");
        assert_eq!(parser.get_object_body(None).unwrap().get_integer(), 7);
        assert!(parser.get_object_body(None).is_none());
    }

    /// Not in PDFium's tests: a stream with a right /Length, with a wrong
    /// one, and without one.
    #[test]
    fn get_indirect_object_stream_lengths() {
        for data in [
            &b"3 1 obj\n<</Length 4>>stream\r\ntest\nendstream\nendobj\n"[..],
            b"3 1 obj\n<</Length 40>>stream\r\ntest\nendstream\nendobj\n",
            b"3 1 obj\n<</Length 2>>stream\r\ntest\nendstream\nendobj\n",
            b"3 1 obj\n<<>>stream\r\ntest\nendstream\nendobj\n",
            b"3 1 obj\n<<>>stream\r\ntest\nendobj\n",
        ] {
            let parser = SyntaxParser::new(Rc::new(ReadOnlySpanStream::new(Vec::from(data))));
            let obj = parser.get_indirect_object(None, ParseType::Strict).unwrap();
            assert_eq!(obj.get_obj_num(), 3);
            assert_eq!(obj.get_gen_num(), 1);
            let stream = obj.as_stream().unwrap();
            assert_eq!(stream.get_raw_size(), 4);
            assert_eq!(stream.get_dict().get_integer_for("Length"), 4);
            assert_eq!(stream.snapshot_data().unwrap().span(), b"test");
            assert_eq!(parser.get_keyword(), "endobj");
        }
    }

    /// Not in PDFium's tests: the recursion limit.
    #[test]
    fn nested_arrays_stop_at_the_recursion_limit() {
        let mut data = vec![b'['; 100];
        data.extend_from_slice(b" 1 ");
        data.extend(vec![b']'; 100]);
        let parser = SyntaxParser::new(Rc::new(ReadOnlySpanStream::new(data)));
        let mut obj = parser.get_object_body(None).unwrap();
        let mut depth = 1;
        loop {
            let next = obj.as_array().and_then(|array| array.get_object_at(0));
            match next {
                Some(next) => {
                    obj = next;
                    depth += 1;
                }
                None => break,
            }
        }
        assert_eq!(depth, SyntaxParser::PARSER_MAX_RECURSION_DEPTH);
    }
}
