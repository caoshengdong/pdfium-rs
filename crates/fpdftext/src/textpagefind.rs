// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdftext/cpdf_textpagefind.cpp, cpdf_textpagefind.h

//! `CPDF_TextPageFind`: search in the text of a page.
//!
//! What is searched for is split at spaces into words. Between two of them the
//! page may have any number of spaces, line breaks and non-breaking spaces. A
//! Chinese, Japanese or Korean character is a word of its own, and between two
//! of these there may be nothing at all.
//!
//! Two searches never end in PDFium and do here: that for an empty string,
//! which finds nothing, and one for whole words that begins with a space and
//! has a first word of one letter, such as `" a"`.

use std::rc::Rc;

use fxcrt::extension::fxsys_is_decimal_digit;

use crate::textpage::{CharIndices, TextPage};
use crate::wide;

const NON_BREAKING_SPACE: u32 = 160;

/// `pdfium::unicode::kRightSingleQuotationMark`
const RIGHT_SINGLE_QUOTATION_MARK: u32 = 0x2019;

/// `CPDF_TextPageFind::Options`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FindOptions {
    /// `bMatchCase`: upper and lower case are different.
    pub match_case: bool,
    /// `bMatchWholeWord`: no letter or digit before or after a match.
    pub match_whole_word: bool,
    /// `bConsecutive`: the next match may overlap this one.
    pub consecutive: bool,
}

/// `IsIgnoreSpaceCharacter`: a character that is a word of its own.
fn is_ignore_space_character(cur_char: u32) -> bool {
    !(cur_char < 255
        || (0x0600..=0x06FF).contains(&cur_char)
        || (0xFE70..=0xFEFF).contains(&cur_char)
        || (0xFB50..=0xFDFF).contains(&cur_char)
        || (0x0400..=0x04FF).contains(&cur_char)
        || (0x0500..=0x052F).contains(&cur_char)
        || (0xA640..=0xA69F).contains(&cur_char)
        || (0x2DE0..=0x2DFF).contains(&cur_char)
        || cur_char == 8467
        || (0x2000..=0x206F).contains(&cur_char))
}

/// What may be between two words.
fn is_space(wc: u32) -> bool {
    matches!(wc, 0x0A | 0x20 | 0x0D | NON_BREAKING_SPACE)
}

/// `IsMatchWholeWord`
fn is_match_whole_word(page_text: &[u32], start_pos: usize, end_pos: usize) -> bool {
    let at = |pos: usize| page_text.get(pos).copied().unwrap_or(0);
    if start_pos > end_pos {
        return false;
    }
    let char_count = end_pos - start_pos + 1;
    // `wchar_t` is signed.
    if char_count == 1 && at(start_pos) as i32 > 255 {
        return true;
    }
    let char_left = if start_pos >= 1 { at(start_pos - 1) } else { 0 };
    let char_right = at(start_pos + char_count);
    // The bounds are not in these ranges, as in PDFium; the letters among them
    // are found below.
    let is_word_char = |c: u32| {
        (c > 0x41 && c < 0x61)
            || (c > 0x61 && c < 0x7A)
            || (c > 0xfb00 && c < 0xfb06)
            || fxsys_is_decimal_digit(c)
            || (0x41..=0x5A).contains(&c)
            || (0x61..=0x7A).contains(&c)
    };
    // A digit beside a match is never a match, so the last check of PDFium,
    // for a digit beside a digit, has nothing left to find.
    !is_word_char(char_left) && !is_word_char(char_right)
}

/// `GetStringCase`
fn get_string_case(mut str: Vec<u32>, match_case: bool) -> Vec<u32> {
    if !match_case {
        wide::make_lower(&mut str);
    }
    str
}

/// `ExtractSubString`, for all the words: what is between spaces. There is an
/// empty one at the front or the back if there is a space.
fn extract_sub_strings(full_string: &[u32]) -> impl Iterator<Item = &[u32]> {
    let mut rest = Some(full_string);
    std::iter::from_fn(move || {
        let str = rest?;
        let end = str.iter().position(|&c| c == 0x20);
        rest = end.map(|end| {
            let after = &str[end + 1..];
            let spaces = after.iter().take_while(|&&c| c == 0x20).count();
            &after[spaces..]
        });
        Some(&str[..end.unwrap_or(str.len())])
    })
}

/// `ExtractFindWhat`
fn extract_find_what(find_what: &[u32]) -> Vec<Vec<u32>> {
    if find_what.iter().all(|&c| c == 0x20) {
        return vec![find_what.to_vec()];
    }

    let mut find_what_array = Vec::new();
    for mut word in extract_sub_strings(find_what) {
        if word.is_empty() {
            find_what_array.push(Vec::new());
            continue;
        }

        let mut pos = 0;
        while let Some(&cur_char) = word.get(pos) {
            if !is_ignore_space_character(cur_char)
                || (pos > 0 && cur_char == RIGHT_SINGLE_QUOTATION_MARK)
            {
                pos += 1;
                continue;
            }
            if pos > 0 {
                find_what_array.push(word[..pos].to_vec());
            }
            find_what_array.push(vec![cur_char]);
            word = &word[pos + 1..];
            pos = 0;
        }

        if !word.is_empty() {
            find_what_array.push(word.to_vec());
        }
    }
    find_what_array
}

/// Finds the words in the text, and remembers for each what it found last: the
/// search starts over after each first word that is not followed by the
/// second, which can be far away.
struct WordFinder<'a> {
    text: &'a [u32],
    words: &'a [Vec<u32>],
    last: Vec<Option<(usize, usize)>>,
}

impl<'a> WordFinder<'a> {
    fn new(text: &'a [u32], words: &'a [Vec<u32>]) -> Self {
        WordFinder {
            text,
            words,
            last: vec![None; words.len()],
        }
    }

    fn find(&mut self, word: usize, start: usize) -> Option<usize> {
        if let Some((from, result)) = self.last[word]
            && (from..=result).contains(&start)
        {
            return Some(result);
        }
        let result = wide::find(self.text, &self.words[word], start)?;
        self.last[word] = Some((start, result));
        Some(result)
    }
}

/// `CPDF_TextPageFind`: a search and where it is. It does not keep the
/// [`TextPage`].
#[derive(Debug, Clone)]
pub struct TextPageFind {
    char_indices: Rc<CharIndices>,
    str_text: Rc<[u32]>,
    find_what_array: Rc<[Vec<u32>]>,
    find_next_start: Option<usize>,
    find_pre_start: Option<usize>,
    res_start: i32,
    res_end: i32,
    options: FindOptions,
}

impl TextPageFind {
    /// `CPDF_TextPageFind::Create`: nothing is found until
    /// [`find_next`](Self::find_next) or [`find_prev`](Self::find_prev) is
    /// called.
    ///
    /// `start_pos` is an index into the text of the page, which has no control
    /// characters and so can be less than the index of the character. With
    /// `None` the search starts at the end, and only
    /// [`find_prev`](Self::find_prev) finds something.
    ///
    /// A character above U+FFFF in `find_what` is found where the page has it
    /// as one entry, and not where it has a surrogate pair, as in PDFium. See
    /// [`create_wide`](Self::create_wide).
    pub fn create(
        text_page: &TextPage,
        find_what: &str,
        options: FindOptions,
        start_pos: Option<usize>,
    ) -> Self {
        Self::create_wide(text_page, &wide::from_str(find_what), options, start_pos)
    }

    /// [`create`](Self::create) for a string of `wchar_t`s, in which there can
    /// be surrogates. It ends at a NUL, if there is one.
    pub fn create_wide(
        text_page: &TextPage,
        find_what: &[u32],
        options: FindOptions,
        start_pos: Option<usize>,
    ) -> Self {
        let find_what: Vec<u32> = find_what.iter().copied().take_while(|&c| c != 0).collect();
        let find_what = get_string_case(find_what, options.match_case);
        let str_text = get_string_case(text_page.get_all_page_text_wide(), options.match_case);
        Self::new(
            Rc::clone(text_page.char_indices()),
            str_text.into(),
            extract_find_what(&find_what).into(),
            options,
            start_pos,
        )
    }

    /// `CPDF_TextPageFind()`
    fn new(
        char_indices: Rc<CharIndices>,
        str_text: Rc<[u32]>,
        find_what_array: Rc<[Vec<u32>]>,
        options: FindOptions,
        start_pos: Option<usize>,
    ) -> Self {
        let (find_next_start, find_pre_start) = match str_text.len().checked_sub(1) {
            Some(last) => (start_pos, Some(start_pos.unwrap_or(last))),
            None => (None, None),
        };
        TextPageFind {
            char_indices,
            str_text,
            find_what_array,
            find_next_start,
            find_pre_start,
            res_start: 0,
            res_end: -1,
            options,
        }
    }

    /// Whether nothing is searched for.
    fn is_find_what_empty(&self) -> bool {
        self.find_what_array.iter().all(Vec::is_empty)
    }

    /// `CPDF_TextPageFind::FindNext`: goes to the next match. If there is none
    /// it returns false, and the current one stays.
    pub fn find_next(&mut self) -> bool {
        let str_len = self.str_text.len();
        let Some(mut start_pos) = self.find_next_start.filter(|start| *start < str_len) else {
            return false;
        };
        if self.is_find_what_empty() {
            return false;
        }

        let str_text = Rc::clone(&self.str_text);
        let words = Rc::clone(&self.find_what_array);
        let mut finder = WordFinder::new(&str_text, &words);
        let is_space_at = |pos: usize| str_text.get(pos).copied().is_some_and(is_space);
        let count = words.len();
        let mut result_pos = 0;
        let mut space_start = false;
        // Where the search for the first word started. To start over there
        // again would go on forever.
        let mut pass_start = start_pos;
        let mut i_word = 0;
        while i_word < count {
            let word = &words[i_word];
            if word.is_empty() {
                if i_word == count - 1 {
                    if start_pos >= str_len {
                        return false;
                    }
                    if is_space_at(start_pos) {
                        result_pos = start_pos + 1;
                        break;
                    }
                    i_word = 0;
                    start_pos = start_pos.max(pass_start + 1);
                    pass_start = start_pos;
                    continue;
                }
                if i_word == 0 {
                    space_start = true;
                }
                i_word += 1;
                continue;
            }
            let Some(found) = finder.find(i_word, start_pos) else {
                return false;
            };
            result_pos = found;

            let end_index = result_pos + word.len() - 1;
            if i_word == 0 {
                self.res_start = result_pos as i32;
            }
            let mut is_match = true;
            if i_word != 0 && !space_start {
                let cur_char = word[0];
                let last_char = words[i_word - 1].last().copied().unwrap_or(0);
                if start_pos == result_pos
                    && !(is_ignore_space_character(last_char)
                        || is_ignore_space_character(cur_char))
                {
                    is_match = false;
                }
                if !(start_pos..result_pos).all(is_space_at) {
                    is_match = false;
                }
            } else if space_start && result_pos > 0 {
                if is_space_at(result_pos - 1) {
                    self.res_start = result_pos as i32 - 1;
                } else {
                    is_match = false;
                    self.res_start = result_pos as i32;
                }
            }
            if self.options.match_whole_word && is_match {
                is_match = is_match_whole_word(&str_text, result_pos, end_index);
            }

            if is_match {
                start_pos = end_index + 1;
                i_word += 1;
            } else {
                i_word = 0;
                let first_word = words.get(usize::from(space_start)).map_or(0, Vec::len);
                start_pos = (self.res_start as usize + first_word).max(pass_start + 1);
                pass_start = start_pos;
            }
        }
        let last_word = words.last().map_or(0, Vec::len);
        self.res_end = (result_pos + last_word) as i32 - 1;
        self.set_starts();
        true
    }

    /// Where to go on from the current match. A -1 is the greatest number, as
    /// in PDFium, for which it is a `size_t`.
    fn set_starts(&mut self) {
        let (next, pre) = if self.options.consecutive {
            (self.res_start + 1, self.res_end - 1)
        } else {
            (self.res_end + 1, self.res_start - 1)
        };
        self.find_next_start = Some(next as isize as usize);
        self.find_pre_start = Some(pre as isize as usize);
    }

    /// `CPDF_TextPageFind::FindPrev`: goes to the match before. If there is
    /// none it returns false, and the current one stays.
    ///
    /// The page is searched from the start each time.
    pub fn find_prev(&mut self) -> bool {
        let Some(pre_start) = self.find_pre_start else {
            return false;
        };

        let mut find_engine = Self::new(
            Rc::clone(&self.char_indices),
            Rc::clone(&self.str_text),
            Rc::clone(&self.find_what_array),
            self.options,
            Some(0),
        );
        let mut found = None;
        while find_engine.find_next() {
            let cur_order = find_engine.get_cur_order();
            let cur_match = find_engine.get_matched_count();
            let end = cur_order.wrapping_add(cur_match);
            if usize::try_from(end).map_or(true, |end| end > pre_start.wrapping_add(1)) {
                break;
            }
            found = Some((cur_order, cur_match));
        }
        let Some((order, matches)) = found.filter(|(order, _)| *order != -1) else {
            return false;
        };

        self.res_start = self.char_indices.text_index_from_char_index(order);
        self.res_end = self
            .char_indices
            .text_index_from_char_index(order + matches - 1);
        self.set_starts();
        true
    }

    /// `CPDF_TextPageFind::GetCurOrder`: the index of the first character of
    /// the match. As long as nothing is found it is that of the first
    /// character of the text, or -1 if there is no text.
    pub fn get_cur_order(&self) -> i32 {
        self.char_indices.char_index_from_text_index(self.res_start)
    }

    /// `CPDF_TextPageFind::GetMatchedCount`: the number of characters of the
    /// match, among them control characters, which the text does not have.
    /// 0 as long as nothing is found, or 1 if there is no text.
    pub fn get_matched_count(&self) -> i32 {
        let res_start = self.char_indices.char_index_from_text_index(self.res_start);
        let res_end = self.char_indices.char_index_from_text_index(self.res_end);
        res_end - res_start + 1
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test for this file; tests/fpdf_text_embeddertest.rs
    // has the searches of its embedder tests.
    use super::*;

    fn find_what(str: &str) -> Vec<String> {
        extract_find_what(&wide::from_str(str))
            .iter()
            .map(|word| wide::to_string(word))
            .collect()
    }

    #[test]
    fn words() {
        assert_eq!(find_what(""), [""]);
        assert_eq!(find_what("  "), ["  "]);
        assert_eq!(find_what("ab"), ["ab"]);
        assert_eq!(find_what("ab  cd"), ["ab", "cd"]);
        assert_eq!(find_what("  ab "), ["", "ab", ""]);
        // Characters that are words.
        assert_eq!(find_what("我的 a食b"), ["我", "的", "a", "食", "b"]);
        assert_eq!(find_what("it\u{2019}s"), ["it\u{2019}s"]);
    }

    #[test]
    fn whole_words() {
        let is_whole =
            |text: &str, start, end| is_match_whole_word(&wide::from_str(text), start, end);
        assert!(is_whole("a cat.", 2, 4));
        assert!(!is_whole("a cats", 2, 4));
        assert!(!is_whole("zcat", 1, 3));
        assert!(!is_whole("Acat", 1, 3));
        assert!(!is_whole("1cat", 1, 3));
        assert!(!is_whole("cat9", 0, 2));
        // Between Z and a.
        assert!(!is_whole("_cat", 1, 3));
        assert!(is_whole("écat", 1, 3));
        assert!(is_whole("x我x", 1, 1));
        assert!(!is_whole("x", 1, 0));
    }

    /// A search in a text that has all its characters.
    fn search(text: &str, what: &str, options: FindOptions) -> TextPageFind {
        let wide = wide::from_str(text);
        TextPageFind::new(
            Rc::new(CharIndices::all(wide.len() as i32)),
            get_string_case(wide, options.match_case).into(),
            extract_find_what(&get_string_case(wide::from_str(what), options.match_case)).into(),
            options,
            Some(0),
        )
    }

    fn all(text: &str, what: &str, options: FindOptions) -> Vec<(i32, i32)> {
        let mut find = search(text, what, options);
        let mut result = Vec::new();
        while find.find_next() {
            result.push((find.get_cur_order(), find.get_matched_count()));
        }
        let mut back = Vec::new();
        while find.find_prev() {
            back.push((find.get_cur_order(), find.get_matched_count()));
        }
        // Back from the last one.
        back.reverse();
        assert_eq!(back, &result[..result.len().saturating_sub(1)]);
        result
    }

    #[test]
    fn matches() {
        let default = FindOptions::default();
        assert_eq!(all("a b\r\na  b", "a b", default), [(0, 3), (5, 4)]);
        assert_eq!(all("ab a-b", "a b", default), []);
        assert_eq!(all("吃食 物", "食物", default), [(1, 3)]);
        assert_eq!(all("one two", "ONE", default), [(0, 3)]);
        let match_case = FindOptions {
            match_case: true,
            ..default
        };
        assert_eq!(all("one ONE", "ONE", match_case), [(4, 3)]);
        assert_eq!(all("", "a", default), []);
    }

    #[test]
    fn searches_that_do_not_end_in_pdfium() {
        let default = FindOptions::default();
        assert_eq!(all("some text", "", default), []);
        let whole_word = FindOptions {
            match_whole_word: true,
            ..default
        };
        assert_eq!(all("x ab a", " a", whole_word), [(4, 2)]);
        assert_eq!(all("x ab", " a", whole_word), []);
    }

    #[test]
    fn many_first_words() {
        let mut text = "a ".repeat(200_000);
        text.push('b');
        assert_eq!(all(&text, "a b", FindOptions::default()), [(399_998, 3)]);
        // The second word is far from each of the first ones.
        assert_eq!(all(&text, "aa b", FindOptions::default()), []);
        let text = "a.".repeat(200_000) + "b";
        assert_eq!(all(&text, "a b", FindOptions::default()), []);
    }
}
