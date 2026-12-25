// Copyright 2026 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/cfx_cttnametable.cpp, cfx_cttnametable.h

//! The family names in a 'name' table.

use crate::font_util::get_u16;

/// `CFX_CTTNameTable`
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CttNameTable {
    family_names: Vec<String>,
}

impl CttNameTable {
    /// `CFX_CTTNameTable(span)`. Where the original keeps UTF-16 surrogates
    /// as two characters, this decodes them.
    pub fn new(name_table: &[u8]) -> Self {
        Self {
            family_names: Self::parse(name_table).unwrap_or_default(),
        }
    }

    fn parse(name_table: &[u8]) -> Option<Vec<String>> {
        let name_count = usize::from(get_u16(name_table, 2)?);
        let string_offset = usize::from(get_u16(name_table, 4)?);
        let str = name_table.get(string_offset..)?;
        let name_record = name_table.get(6..)?;
        let mut family_names = Vec::new();
        for record in name_record.as_chunks::<12>().0.iter().take(name_count) {
            let field =
                |index: usize| u16::from_be_bytes([record[index * 2], record[index * 2 + 1]]);
            let platform_id = field(0);
            if field(3) != 1 {
                continue;
            }

            let name_length = usize::from(field(4));
            let name_offset = usize::from(field(5));
            let Some(name) = str.get(name_offset..name_offset + name_length) else {
                continue;
            };

            family_names.push(if platform_id != 1 {
                let units = name
                    .as_chunks()
                    .0
                    .iter()
                    .map(|unit| u16::from_be_bytes(*unit));
                char::decode_utf16(units)
                    .map(|ch| ch.unwrap_or(char::REPLACEMENT_CHARACTER))
                    .collect()
            } else {
                name.iter().map(|&ch| char::from(ch)).collect()
            });
        }
        Some(family_names)
    }

    /// `GetFamilyNames`
    pub fn get_family_names(&self) -> &[String] {
        &self.family_names
    }

    /// `AddFamilyName`
    pub fn add_family_name(&mut self, name: &str) {
        self.family_names.push(name.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table with one name record.
    fn table(
        platform_id: u8,
        encoding_id: u8,
        name_id: u8,
        length: u8,
        offset: u8,
        string: &[u8],
    ) -> Vec<u8> {
        #[rustfmt::skip]
        let mut data = vec![
            0x00, 0x00,         // format
            0x00, 0x01,         // count = 1
            0x00, 0x12,         // string_offset = 18
            0x00, platform_id,
            0x00, encoding_id,
            0x04, 0x09,         // language_id
            0x00, name_id,
            0x00, length,
            0x00, offset,
        ];
        data.extend_from_slice(string);
        data
    }

    #[test]
    fn empty() {
        assert!(CttNameTable::default().get_family_names().is_empty());
        assert!(CttNameTable::new(&[]).get_family_names().is_empty());
    }

    #[test]
    fn truncated_header() {
        let table = CttNameTable::new(&[0x00, 0x00, 0x00, 0x01]);
        assert!(table.get_family_names().is_empty());
    }

    #[test]
    fn invalid_string_offset() {
        let table = CttNameTable::new(&[
            0x00, 0x00, // format
            0x00, 0x01, // count = 1
            0xFF, 0xFF, // string_offset = 65535 (out of bounds)
        ]);
        assert!(table.get_family_names().is_empty());
    }

    #[test]
    fn add_family_name() {
        let mut table = CttNameTable::default();
        table.add_family_name("First");
        table.add_family_name("Second");
        assert_eq!(["First", "Second"], table.get_family_names());
    }

    #[test]
    fn parse_macintosh_record() {
        // Exact bounds without trailing padding.
        let table = CttNameTable::new(&table(1, 0, 1, 4, 0, b"Test"));
        assert_eq!(["Test"], table.get_family_names());
    }

    #[test]
    fn parse_windows_record() {
        let table = CttNameTable::new(&table(3, 1, 1, 8, 0, b"\0T\0e\0s\0t"));
        assert_eq!(["Test"], table.get_family_names());
    }

    #[test]
    fn parse_non_family_name_record() {
        // name_id = 2 (not family name)
        let table = CttNameTable::new(&table(3, 1, 2, 8, 0, b"\0B\0o\0l\0d"));
        assert!(table.get_family_names().is_empty());
    }

    #[test]
    fn parse_out_of_bounds_record() {
        // Offset points beyond string storage.
        let table = CttNameTable::new(&table(1, 0, 1, 4, 32, b"Test"));
        assert!(table.get_family_names().is_empty());
    }
}
