// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_simple_parser.cpp,
// cpdf_simple_parser.h

//! Splitting bytes into the words of the PDF syntax.

use crate::utility::{pdf_char_is_delimiter, pdf_char_is_line_ending, pdf_char_is_whitespace};

/// `CPDF_SimpleParser`: gives the words of some bytes, one after the other,
/// without making objects of them.
#[derive(Debug, Clone)]
pub struct SimpleParser<'a> {
    data: &'a [u8],
    /// The current unread position.
    cur_position: u32,
}

impl<'a> SimpleParser<'a> {
    /// `CPDF_SimpleParser(pdfium::span<const uint8_t> input)`
    pub fn new(input: &'a [u8]) -> Self {
        SimpleParser {
            data: input,
            cur_position: 0,
        }
    }

    /// `CPDF_SimpleParser::SetCurrentPosition`
    pub fn set_current_position(&mut self, position: u32) {
        self.cur_position = position;
    }

    /// `CPDF_SimpleParser::GetCurrentPosition`
    pub fn get_current_position(&self) -> u32 {
        self.cur_position
    }

    /// The byte at `position`, if there is one.
    fn at(&self, position: u32) -> Option<u8> {
        self.data.get(position as usize).copied()
    }

    /// `CPDF_SimpleParser::GetWord`: the next word, empty at the end of the
    /// data. A string in parentheses or angle brackets is one word, with
    /// its brackets.
    pub fn get_word(&mut self) -> &'a [u8] {
        let Some(start_char) = self.skip_spaces_and_comments() else {
            return &[];
        };

        let start_position = self.cur_position - 1;

        if !pdf_char_is_delimiter(start_char) {
            return self.handle_non_delimiter();
        }

        match start_char {
            b'/' => self.handle_name(),
            b'<' => self.handle_begin_angle_bracket(),
            b'>' => self.handle_end_angle_bracket(),
            b'(' => self.handle_parentheses(),
            _ => self.get_data_to_current_position(start_position),
        }
    }

    /// `CPDF_SimpleParser::GetDataToCurrentPosition`: the data from
    /// `start_position` to the current position.
    fn get_data_to_current_position(&self, start_position: u32) -> &'a [u8] {
        self.data
            .get(start_position as usize..self.cur_position as usize)
            .unwrap_or(&[])
    }

    /// `CPDF_SimpleParser::SkipSpacesAndComments`: skips whitespace and
    /// comment lines. Returns the first parseable character if the data can
    /// still be parsed, `None` otherwise.
    fn skip_spaces_and_comments(&mut self) -> Option<u8> {
        loop {
            // Skip whitespaces.
            let mut cur_char = self.at(self.cur_position)?;
            self.cur_position += 1;
            while pdf_char_is_whitespace(cur_char) {
                cur_char = self.at(self.cur_position)?;
                self.cur_position += 1;
            }

            if cur_char != b'%' {
                return Some(cur_char);
            }

            // Skip comments.
            loop {
                cur_char = self.at(self.cur_position)?;
                self.cur_position += 1;
                if pdf_char_is_line_ending(cur_char) {
                    break;
                }
            }
        }
    }

    /// `CPDF_SimpleParser::HandleName`
    fn handle_name(&mut self) -> &'a [u8] {
        let start_position = self.cur_position - 1;
        while let Some(cur_char) = self.at(self.cur_position) {
            // Stop parsing after encountering a whitespace or delimiter.
            if pdf_char_is_whitespace(cur_char) || pdf_char_is_delimiter(cur_char) {
                return self.get_data_to_current_position(start_position);
            }
            self.cur_position += 1;
        }
        &[]
    }

    /// `CPDF_SimpleParser::HandleBeginAngleBracket`
    fn handle_begin_angle_bracket(&mut self) -> &'a [u8] {
        let start_position = self.cur_position - 1;
        let Some(mut cur_char) = self.at(self.cur_position) else {
            return self.get_data_to_current_position(start_position);
        };
        self.cur_position += 1;

        // Stop parsing if encountering "<<".
        if cur_char == b'<' {
            return self.get_data_to_current_position(start_position);
        }

        // Continue parsing until end of the data or closing bracket.
        while cur_char != b'>' {
            let Some(next) = self.at(self.cur_position) else {
                break;
            };
            cur_char = next;
            self.cur_position += 1;
        }
        self.get_data_to_current_position(start_position)
    }

    /// `CPDF_SimpleParser::HandleEndAngleBracket`
    fn handle_end_angle_bracket(&mut self) -> &'a [u8] {
        let start_position = self.cur_position - 1;
        if self.at(self.cur_position) == Some(b'>') {
            self.cur_position += 1;
        }
        self.get_data_to_current_position(start_position)
    }

    /// `CPDF_SimpleParser::HandleParentheses`
    fn handle_parentheses(&mut self) -> &'a [u8] {
        let start_position = self.cur_position - 1;
        let mut level = 1;
        while level > 0 {
            let Some(cur_char) = self.at(self.cur_position) else {
                break;
            };
            self.cur_position += 1;
            if cur_char == b'(' {
                level += 1;
            } else if cur_char == b')' {
                level -= 1;
            }
        }
        self.get_data_to_current_position(start_position)
    }

    /// `CPDF_SimpleParser::HandleNonDelimiter`
    fn handle_non_delimiter(&mut self) -> &'a [u8] {
        let start_position = self.cur_position - 1;
        while let Some(cur_char) = self.at(self.cur_position) {
            if pdf_char_is_delimiter(cur_char) || pdf_char_is_whitespace(cur_char) {
                break;
            }
            self.cur_position += 1;
        }
        self.get_data_to_current_position(start_position)
    }
}

#[cfg(test)]
mod tests {
    // Ported from PDFium: core/fpdfapi/parser/cpdf_simple_parser_unittest.cpp

    use super::*;

    #[test]
    fn simple_parser_test_get_word() {
        let test_data: &[(&[u8], &[u8])] = &[
            // Empty src string.
            (b"", b""),
            // Content with whitespaces only.
            (b" \t \0 \n", b""),
            // Content with comments only.
            (b"%this is a test case\r\n%2nd line", b""),
            // Mixed whitespaces and comments.
            (b" \t \0%try()%haha\n %another line \x07a", b""),
            // Name.
            (b"/", b""),
            (b"/99", b""),
            (b"/99}", b"/99"),
            (b" /Tester ", b"/Tester"),
            // String.
            (b"\t(nice day)!\n ", b"(nice day)"),
            // String with nested braces.
            (b"\t(It is a (long) day)!\n ", b"(It is a (long) day)"),
            // String with escaped chars.
            (
                b"\t(It is a \\(long\\) day!)hi\n ",
                b"(It is a \\(long\\) day!)",
            ),
            // Angle brackets.
            (b"<", b"<"),
            (b">", b">"),
            // Hex string.
            (b" \n<4545acdfedertt>abc ", b"<4545acdfedertt>"),
            (b" \n<4545a<ed>ertt>abc ", b"<4545a<ed>"),
            // Dictionary.
            (b"<</oc 234 /color 2 3 R>>", b"<<"),
            (b"\t\t<< /abc>>", b"<<"),
            // Parentheses.
            (b"(\\", b"(\\"),
            // Handling ending delimiters.
            (b"> little bear", b">"),
            (b") another bear", b")"),
            (b">> end ", b">>"),
            // No ending delimiters.
            (b"(sdfgfgbcv", b"(sdfgfgbcv"),
            // Other delimiters.
            (b"}", b"}"),
            // Regular cases.
            (b"apple pear", b"apple"),
            (b" pi=3.1415 ", b"pi=3.1415"),
            (b" p t x c ", b"p"),
            (b" pt\0xc ", b"pt"),
            (b" $^&&*\t\0sdff ", b"$^&&*"),
            (b"\n\r+3.5656 -11.0", b"+3.5656"),
        ];
        for (i, &(input, expected)) in test_data.iter().enumerate() {
            let mut parser = SimpleParser::new(input);
            assert_eq!(parser.get_word(), expected, " for case {i}");
        }
    }

    #[test]
    fn simple_parser_test_bug358381390() {
        const INPUT: &[u8] = b"1 beginbfchar\n<01> <>\nendbfchar\n1 beginbfchar\0";
        let mut parser = SimpleParser::new(INPUT);
        assert_eq!(parser.get_word(), b"1");
        assert_eq!(parser.get_word(), b"beginbfchar");
        assert_eq!(parser.get_word(), b"<01>");
        assert_eq!(parser.get_word(), b"<>");
        assert_eq!(parser.get_word(), b"endbfchar");
        assert_eq!(parser.get_word(), b"1");
        assert_eq!(parser.get_word(), b"beginbfchar");
        assert_eq!(parser.get_word(), b"");
    }
}
