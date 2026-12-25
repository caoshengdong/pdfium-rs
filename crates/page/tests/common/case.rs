// Copyright 2014 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! The cases of the reference tests: lines of words, from which objects are
//! made. `tests/data/cases.txt` says how they are written; `Case` of
//! `tests/data/ref/case.h` reads them for PDFium.

use std::rc::Rc;

use fpdf_page::docpagedata::DocPageData;
use fxcrt::ByteString;
use parser::{
    Array, Boolean, Dictionary, Document, Name, Null, Number, Object, PdfString, Reference, Stream,
};

pub fn from_hex(word: &str) -> Vec<u8> {
    // `word` is "<" hex digits ">".
    let digits = &word.as_bytes()[1..word.len() - 1];
    digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

/// The bytes of a `"text"` or `<hex>` word.
pub fn data_of(word: &str) -> Vec<u8> {
    match word.strip_prefix('"') {
        Some(text) => text.as_bytes().to_vec(),
        None => from_hex(word),
    }
}

pub fn is_float_word(word: &str) -> bool {
    word.contains(['.', 'e', 'E', 'n', 'N'])
}

pub fn parse_float(word: &str) -> f32 {
    word.parse().unwrap()
}

/// The words of a line: separated by spaces; a word that starts with a
/// quote goes on to the next quote, which is left out.
pub fn words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut rest = line;
    loop {
        rest = rest.trim_start_matches(' ');
        if rest.is_empty() {
            return words;
        }
        if let Some(text) = rest.strip_prefix('"') {
            let end = text.find('"').unwrap_or(text.len());
            words.push(format!("\"{}", &text[..end]));
            rest = text.get(end + 1..).unwrap_or("");
        } else {
            let end = rest.find(' ').unwrap_or(rest.len());
            words.push(rest[..end].to_string());
            rest = &rest[end..];
        }
    }
}

/// A line of words that is being read.
pub struct Case {
    pub words: Vec<String>,
    pub pos: usize,
    pub doc: Rc<Document>,
    pub out: Vec<String>,
}

impl Case {
    pub fn new(words: Vec<String>) -> Self {
        Case {
            words,
            pos: 0,
            doc: Document::new(None, Some(DocPageData::new())),
            out: Vec::new(),
        }
    }

    pub fn at_end(&self) -> bool {
        self.pos >= self.words.len()
    }

    pub fn peek(&self) -> &str {
        &self.words[self.pos]
    }

    pub fn next(&mut self) -> String {
        self.pos += 1;
        self.words[self.pos - 1].clone()
    }

    /// Skips the ";" that ends a part, if the case is there.
    pub fn skip_separator(&mut self) {
        if !self.at_end() && self.peek() == ";" {
            self.pos += 1;
        }
    }

    /// The floats up to the next ";".
    pub fn floats(&mut self) -> Vec<f32> {
        let mut values = Vec::new();
        while !self.at_end() && self.peek() != ";" {
            values.push(parse_float(&self.next()));
        }
        self.skip_separator();
        values
    }

    /// An object. As in the driver, a stream inside an array or a
    /// dictionary becomes an object of the document, and a reference to it
    /// takes its place.
    pub fn object(&mut self, top_level: bool) -> Object {
        let word = self.next();
        match word.as_str() {
            "[" => {
                let array = Array::new();
                while self.peek() != "]" {
                    let element = self.object(false);
                    array.append(element);
                }
                self.next();
                array.into()
            }
            "<<" => self.dictionary().into(),
            "stream" => {
                let data = data_of(&self.next());
                self.next(); // "<<"
                let stream = Stream::from_data(data, self.dictionary());
                if top_level {
                    return stream.into();
                }
                let objnum = self.doc.add_indirect_object(stream);
                Reference::new(Some(self.doc.holder()), objnum).into()
            }
            "null" => Null::new().into(),
            "true" | "false" => Boolean::new(word == "true").into(),
            _ if word.starts_with('/') => Name::new(&word[1..]).into(),
            _ if word.starts_with(['"', '<']) => {
                PdfString::new(ByteString::from(data_of(&word).as_slice())).into()
            }
            _ if is_float_word(&word) => Number::new_float(parse_float(&word)).into(),
            _ => Number::new_int(word.parse().unwrap()).into(),
        }
    }

    /// The rest of a dictionary whose "<<" was read.
    pub fn dictionary(&mut self) -> Rc<Dictionary> {
        let dict = Dictionary::new();
        while self.peek() != ">>" {
            let key = self.next();
            let value = self.object(false);
            dict.set_for(&key[1..], value);
        }
        self.next();
        dict
    }

    pub fn page_data(&self) -> Rc<DocPageData> {
        DocPageData::from_document(&self.doc).unwrap()
    }
}
